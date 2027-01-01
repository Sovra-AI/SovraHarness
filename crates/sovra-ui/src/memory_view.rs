//! Everything Sovra remembers about a person, on one page: whether it is
//! learning now, a box to tell it something, the list of what is saved, and
//! the one detail that is open. What is looked at less often has a part of its
//! own, one press away.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Selectable as _,
    button::Button,
    h_flex,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Pixels, Point, Render, Role, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, Task, TestSupportExt as _, Window,
    canvas, div,
};
use sovra_core::{
    Command, EpisodeId, FactId, MemoryAction, MemoryCorrection, MemoryListQuery, MemoryReviewEvent,
    MemoryReviewResult, MemoryReviewState, MemorySemanticStatus, MemorySourceQuery, MemoryStatus,
    MemorySubjectQuery,
};

use crate::{
    RuntimeClient,
    design::{self, SovraStyled as _, Surface, TextRole},
    models_view::ModelsView,
    projects_view::parts::{self, Line, State},
};

mod detail;
mod directory;
mod exploration;
mod graph;
pub(crate) use graph::viewport::{Frame, Viewport};
mod lately;
mod list;
mod meaning;
mod note;
mod repeats;
mod source_browser;

/// The list and what is changed are asked for under numbers of their own, so
/// that none of the three takes the answer meant for another.
const LIST_REQUESTS: u64 = 1 << 61;
const CHANGE_REQUESTS: u64 = 1 << 60;
/// Looking whether the open detail was changed somewhere else, out of sight.
const CHECK_REQUESTS: u64 = 1 << 59;
/// How long the typing has to rest before the list is searched.
const SEARCH_WAIT: std::time::Duration = std::time::Duration::from_millis(300);
/// The store takes no longer search than this.
const LONGEST_SEARCH: usize = 512;
/// How many details the way back goes through.
const LONGEST_TRAIL: usize = 32;
/// How long the group has to take what was shared before the page says that
/// it has heard nothing.
const SHARE_WAIT: std::time::Duration = std::time::Duration::from_secs(10);
/// The mark that puts corrected and removed details in the list. What is said
/// about removing names it, so that the words are found again.
const WITH_HISTORY: &str = "Include corrected and removed details";
/// Said by each box where Enter does not start a new line.
const ENTER_SAVES: &str = "Enter saves. Shift+Enter starts a new line.";

/// What the page shows. Each but the list takes the place of the whole page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Part {
    #[default]
    List,
    Subjects,
    Records,
    Picture,
    Repeats,
    Lately,
    Meaning,
}

impl Part {
    fn title(self) -> &'static str {
        match self {
            Self::List => "Everything saved about you",
            Self::Subjects => "People, places and projects",
            Self::Records => "Original records",
            Self::Picture => "How these details go together",
            Self::Repeats => "Check for repeats",
            Self::Lately => "What was learned lately",
            Self::Meaning => "Search by meaning",
        }
    }

    /// What the way back to it is called.
    fn way_back(self) -> &'static str {
        match self {
            Self::List => "Back to About you",
            Self::Subjects => "Back to people, places and projects",
            Self::Records => "Back to original records",
            Self::Picture => "Back to the picture",
            Self::Repeats => "Back to the repeats",
            Self::Lately => "Back to what was learned lately",
            Self::Meaning => "Back to search by meaning",
        }
    }
}

/// Beside what a message stands: what was pressed is where the eye is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Spot {
    Note,
    List,
    Detail,
    Record,
    Repeats,
    Lately,
    Meaning,
}

/// What was done, or why it was not.
struct Said {
    spot: Spot,
    words: String,
    wrong: bool,
}

/// What was asked to be changed and is not answered yet. What is said when the
/// answer comes follows from this, never from what is open by then.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Sent {
    Note(String),
    Correction(FactId, String),
    Removal(FactId),
    StopRecord(EpisodeId),
    Retry,
    Joins,
    SearchHelper,
}

impl Sent {
    fn of(action: &MemoryAction) -> Option<Self> {
        match action {
            MemoryAction::Remember(note) => Some(Self::Note(note.text.clone())),
            MemoryAction::Correct(correction) => Some(Self::Correction(
                correction.target.clone(),
                correction.text.clone(),
            )),
            MemoryAction::Remove(id) | MemoryAction::StopUsing(id) => {
                Some(Self::Removal(id.clone()))
            }
            MemoryAction::StopSource(id) => Some(Self::StopRecord(id.clone())),
            MemoryAction::RetryFailed => Some(Self::Retry),
            MemoryAction::KeepSameDetails(_) => Some(Self::Joins),
            MemoryAction::ConfigureSemantic(_) => Some(Self::SearchHelper),
            MemoryAction::List(_)
            | MemoryAction::ListSubjects(_)
            | MemoryAction::ListSources(_)
            | MemoryAction::Inspect(_)
            | MemoryAction::InspectSource(_) => None,
        }
    }

    fn spot(&self) -> Spot {
        match self {
            Self::Note(_) => Spot::Note,
            Self::Correction(..) | Self::Removal(_) => Spot::Detail,
            Self::StopRecord(_) => Spot::Record,
            Self::Retry => Spot::Lately,
            Self::Joins => Spot::Repeats,
            Self::SearchHelper => Spot::Meaning,
        }
    }

    /// What is said when it could not be done.
    fn refused(&self, reason: &str) -> String {
        match self {
            Self::Note(_) => format!("That was not saved. {reason} Your words are still here."),
            Self::Correction(..) => {
                format!("That was not saved. {reason} Your words are still here.")
            }
            Self::Removal(_) => format!("That was not removed. {reason}"),
            Self::StopRecord(_) => format!("Sovra still uses this record. {reason}"),
            Self::Retry => format!("The messages could not be tried again. {reason}"),
            Self::Joins => format!("They were not joined. {reason}"),
            Self::SearchHelper => format!("That was not changed. {reason}"),
        }
    }
}

/// The store names the kind of trouble before the trouble. A person needs only
/// what happened, as a sentence.
fn plain_reason(error: &str) -> String {
    if error.starts_with("not found: ") {
        return "It is not saved here any more.".into();
    }
    let words = [
        "invalid memory request: ",
        "memory store unavailable: ",
        "memory query failed: ",
    ]
    .iter()
    .find_map(|kind| error.strip_prefix(kind))
    .unwrap_or(error)
    .trim();
    sentence(words)
}

/// Words from a line, or from further inside Sovra, as a sentence of their own.
fn sentence(words: &str) -> String {
    let mut letters = words.chars();
    let Some(first) = letters.next() else {
        return String::new();
    };
    let ends = words.ends_with(['.', '!', '?', '…']);
    let end = if ends { "" } else { "." };
    format!("{}{}{end}", first.to_uppercase(), letters.as_str())
}

/// What is shown, then what is known about it, as a screen reader says it.
fn then(words: &str, more: &str) -> String {
    let ends = words.ends_with(['.', '!', '?', '…']);
    format!("{words}{} {more}", if ends { "" } else { "." })
}

#[derive(Default)]
struct CaptureView {
    dirty: bool,
    new_details: bool,
    /// Saved, corrected or removed on a phone, or elsewhere in Sovra.
    elsewhere: bool,
    result: Option<String>,
}

/// The detail whose records are read, and the way back to it.
#[derive(Clone)]
struct SupportingDetail {
    id: FactId,
    label: String,
    from_chat: bool,
    part: Part,
    trail: Vec<FactId>,
}

/// What is open was changed somewhere else while it was being read.
#[derive(Default)]
struct Elsewhere {
    /// The wording that took its place, when there is one.
    newer: Option<FactId>,
}

/// Words on their way to the group. They are shared once the group's own list
/// has them, and not before.
struct ShareSent {
    id: FactId,
    text: String,
    goes_to: String,
    group: sovra_core::group::GroupId,
    /// What was shared from here before. It can read the same, and is not the
    /// answer.
    before: HashSet<sovra_core::group::OpHash>,
    /// What was wrong in Groups before, or was said here already.
    known: Option<sovra_core::group::GroupProblem>,
    /// Runs until there is an answer, or for as long as one is waited for. A
    /// late answer still counts.
    wait: Option<Task<()>>,
}

/// A detail being put right.
struct Editing {
    id: FactId,
    /// What it says now, to know whether anything was typed.
    was: String,
    /// The words come from an earlier visit.
    begun_before: bool,
}

/// What the page is to do about the list once it is drawn: what a press
/// changes can stand far from where it was pressed.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Reach {
    #[default]
    Stay,
    /// Bring the top of the list down into sight, if it is above it.
    IfAbove,
    /// Put the top of the list at the top of the page.
    Always,
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "independent view flags; a state enum would be artificial"
)]
pub(crate) struct MemoryView {
    /// The list of what is saved. It is searched and renewed by itself, while
    /// a detail stays open beside it.
    list: MemoryReviewState,
    /// What was opened to be read: a detail, a record, the records, the names.
    state: MemoryReviewState,
    /// What is changed. Opening something else never loses the answer.
    changes: MemoryReviewState,
    sent: Option<Sent>,
    said: Option<Said>,
    /// What the open detail is now, after a change made somewhere else.
    check: MemoryReviewState,
    elsewhere: Option<Elsewhere>,
    /// Whether the list has been answered once. Before that it is not empty,
    /// only not there yet.
    listed: bool,
    /// The person's zone, from the runtime via the shell; UTC until reported.
    zone: sovra_core::LocalZone,
    /// Whether Sovra is learning now, and the page's own scroller: both belong
    /// to the frame this view stands in.
    status: MemoryStatus,
    scroll: Option<ScrollHandle>,
    /// How far down a part was when something took its place.
    left: Vec<(Part, Point<Pixels>)>,
    reach: Rc<Cell<Reach>>,
    /// What was said last has not been brought into sight yet.
    said_waits: Rc<Cell<bool>>,
    navigation_request: Option<u64>,
    page_focus: FocusHandle,
    models: Entity<ModelsView>,
    width_class: design::WidthClass,

    part: Part,
    open: Option<FactId>,
    reading: Option<EpisodeId>,
    /// Opened from a reply in a chat. It stands by itself, and the frame has
    /// the way back to that chat.
    from_chat: bool,
    trail: Vec<FactId>,
    supporting: Option<SupportingDetail>,
    expanded_source: Option<EpisodeId>,
    more_open: bool,

    query: MemoryListQuery,
    /// Where each newer page of the list began, the newest first.
    newer: Vec<Option<sovra_core::MemoryCursor>>,
    search: Entity<InputState>,
    search_wait: Option<Task<()>>,
    subject_query: MemorySubjectQuery,
    subject_search: Entity<InputState>,
    source_query: MemorySourceQuery,
    source_search: Entity<InputState>,
    /// A record was changed since the list of them was asked for.
    records_changed: bool,
    embedding_search: Entity<InputState>,
    choosing: bool,
    _typed: Vec<gpui_kit::Subscription>,

    note: Entity<TextareaState>,
    /// The note that was just saved: it leaves the box at the next drawing,
    /// unless something else was typed there by then.
    note_saved: Option<String>,
    correction: Entity<TextareaState>,
    editing: Option<Editing>,
    /// Words on their way into the box of the correction.
    filling: Option<String>,
    /// Asked whether what was typed may go.
    dropping: bool,
    /// Corrections that were begun and not saved.
    drafts: HashMap<FactId, String>,
    removing: Option<FactId>,
    source_stop: Option<EpisodeId>,
    /// The saved detail being reworded before it is shared with the group.
    sharing: Option<FactId>,
    share_draft: Entity<TextareaState>,
    share_words: HashMap<FactId, String>,
    /// Share with the whole group (`None`) or just this person.
    share_to: Option<sovra_core::group::PersonId>,
    share_sent: Option<ShareSent>,
    _groups: gpui_kit::Subscription,

    capture: CaptureView,
    /// Detail or chat chosen in the picture. Dropped when that detail leaves the page.
    graph_selection: Option<sovra_core::MemoryGraphNodeId>,
    /// Pan, zoom, hover, dragged details and link filters of the picture.
    graph: graph::GraphState,
    /// Local repeat check. Empty until the person asks, and cleared when the page reloads.
    duplicates: Option<sovra_core::MemoryDuplicateReport>,
    /// Earlier-wording links already sent for the page on screen, so pressing
    /// "Check for repeats" again does not send them again. The page itself does
    /// not show a new link until it is loaded again.
    links_sent: HashSet<(FactId, FactId)>,
    /// Close-wording pairs shown as joined while the store has yet to answer.
    /// They go back to waiting when it refuses.
    joins_waiting: Vec<sovra_core::MemoryStatementPair>,
}

/// Sends `action` under the next number of `state`. What cannot be sent is
/// answered at once.
fn post(state: &mut MemoryReviewState, action: MemoryAction, cx: &gpui_kit::App) -> u64 {
    let command = state.begin(action);
    let request_id = command.request_id;
    if let Err(error) = cx
        .global::<RuntimeClient>()
        .0
        .send(Command::Memory(command))
    {
        state.apply(&MemoryReviewEvent {
            request_id,
            result: Err(error.to_string()),
        });
    }
    request_id
}

/// The words in a search box, as long as the store takes them.
fn search_words(input: &Entity<InputState>, cx: &gpui_kit::App) -> String {
    let typed = input.read(cx).value();
    let typed = typed.trim();
    let mut end = typed.len().min(LONGEST_SEARCH);
    while !typed.is_char_boundary(end) {
        end -= 1;
    }
    typed[..end].to_owned()
}

impl MemoryView {
    /// Dates on this page are shown on the person's own day.
    pub(crate) fn set_zone(&mut self, zone: sovra_core::LocalZone, cx: &mut Context<Self>) {
        if self.zone != zone {
            self.zone = zone;
            cx.notify();
        }
    }

    pub(crate) fn new(
        models: Entity<ModelsView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = |hint: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(hint))
        };
        let embedding_search = field("Find a search helper…", window, cx);
        let search = field("Search what is saved about you", window, cx);
        let subject_search = field("Find a person, place or project", window, cx);
        let source_search = field("Search the original words", window, cx);
        // Enter saves, as it sends in a chat. Shift and Enter begins a new line.
        let own_words = |hint: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| {
                TextareaState::new(window, cx)
                    .placeholder(hint)
                    .auto_grow(1, 5)
                    .submit_on_enter(true)
            })
        };
        let note = own_words("For example: I prefer short answers", window, cx);
        let correction = own_words("", window, cx);
        let typed = vec![
            cx.subscribe(&embedding_search, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.subscribe(&search, |view, _, event: &InputEvent, cx| {
                view.typed(Part::List, event, cx);
            }),
            cx.subscribe(&subject_search, |view, _, event: &InputEvent, cx| {
                view.typed(Part::Subjects, event, cx);
            }),
            cx.subscribe(&source_search, |view, _, event: &InputEvent, cx| {
                view.typed(Part::Records, event, cx);
            }),
            cx.subscribe(&note, |view, _, event: &InputEvent, cx| match event {
                InputEvent::Change => view.unsay(Spot::Note, cx),
                InputEvent::PressEnter { shift: false, .. } => view.save_note(cx),
                InputEvent::PressEnter { .. } | InputEvent::Focus | InputEvent::Blur => {}
            }),
            cx.subscribe(&correction, |view, _, event: &InputEvent, cx| match event {
                InputEvent::Change => {
                    view.unsay(Spot::Detail, cx);
                    // The line in the list says whether it is saved.
                    cx.notify();
                }
                InputEvent::PressEnter { shift: false, .. } => view.save_correction(cx),
                InputEvent::PressEnter { .. } | InputEvent::Focus | InputEvent::Blur => {}
            }),
        ];
        let groups = cx.observe(&models, |view, _, cx| view.follow_share(cx));
        Self {
            list: MemoryReviewState::counting_from(LIST_REQUESTS),
            state: MemoryReviewState::default(),
            changes: MemoryReviewState::counting_from(CHANGE_REQUESTS),
            sent: None,
            said: None,
            check: MemoryReviewState::counting_from(CHECK_REQUESTS),
            elsewhere: None,
            listed: false,
            zone: sovra_core::LocalZone::utc(),
            status: MemoryStatus::Loading,
            scroll: None,
            left: Vec::new(),
            reach: Rc::default(),
            said_waits: Rc::default(),
            navigation_request: None,
            page_focus: cx.focus_handle(),
            models,
            width_class: design::WidthClass::Compact,
            part: Part::List,
            open: None,
            reading: None,
            from_chat: false,
            trail: Vec::new(),
            supporting: None,
            expanded_source: None,
            more_open: false,
            query: MemoryListQuery::default(),
            newer: Vec::new(),
            search,
            search_wait: None,
            subject_query: MemorySubjectQuery::default(),
            subject_search,
            source_query: MemorySourceQuery::default(),
            source_search,
            records_changed: false,
            embedding_search,
            choosing: false,
            _typed: typed,
            note,
            note_saved: None,
            correction,
            editing: None,
            filling: None,
            dropping: false,
            drafts: HashMap::new(),
            removing: None,
            source_stop: None,
            sharing: None,
            share_draft: cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 5)),
            share_words: HashMap::new(),
            share_to: None,
            share_sent: None,
            _groups: groups,
            capture: CaptureView::default(),
            graph_selection: None,
            graph: graph::GraphState::default(),
            duplicates: None,
            links_sent: HashSet::new(),
            joins_waiting: Vec::new(),
        }
    }

    /// What the frame knows and this page shows: whether Sovra is learning
    /// now, and the scroller it lies in.
    pub(crate) fn stands_in(&mut self, scroll: &ScrollHandle, status: &MemoryStatus) {
        if self.scroll.is_none() {
            self.scroll = Some(scroll.clone());
        }
        if self.status != *status {
            self.status = status.clone();
        }
    }

    // What is asked of the store.

    fn read(&mut self, action: MemoryAction, cx: &mut Context<Self>) {
        self.navigation_request = Some(post(&mut self.state, action, cx));
        cx.notify();
    }

    /// Whether what was opened is still on its way.
    fn fetching(&self) -> bool {
        self.state.loading && self.navigation_request.is_some()
    }

    /// One change at a time: its buttons rest until the answer is there.
    fn change(&mut self, action: MemoryAction, cx: &mut Context<Self>) {
        if self.changes.loading {
            return;
        }
        self.sent = Sent::of(&action);
        self.said = None;
        post(&mut self.changes, action, cx);
        if let Some(error) = self.changes.error.take() {
            self.refused(&error);
        }
        cx.notify();
    }

    /// Asks for the list from its newest page on, with what is in its search box.
    pub(crate) fn load(&mut self, cx: &mut Context<Self>) {
        self.search_wait = None;
        self.query.search = search_words(&self.search, cx);
        self.query.before = None;
        self.newer.clear();
        self.refresh(cx);
    }

    /// Asks for the same page of the list again.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.capture.new_details = false;
        self.capture.dirty = false;
        self.capture.elsewhere = false;
        post(&mut self.list, MemoryAction::List(self.query.clone()), cx);
        cx.notify();
    }

    /// Something was typed in a search box. It is looked for as soon as the
    /// typing rests, and at once after Enter.
    fn typed(&mut self, part: Part, event: &InputEvent, cx: &mut Context<Self>) {
        match event {
            InputEvent::Change => {
                self.search_wait = Some(cx.spawn(async move |view, cx| {
                    cx.background_executor().timer(SEARCH_WAIT).await;
                    let _ = view.update(cx, |view, cx| view.look_for_typed(part, false, cx));
                }));
            }
            InputEvent::PressEnter { .. } => self.look_for_typed(part, true, cx),
            InputEvent::Focus | InputEvent::Blur => {}
        }
    }

    /// Looks for what is in the search box now, unless that is on its way
    /// already. Enter also begins again from the newest.
    fn look_for_typed(&mut self, part: Part, pressed: bool, cx: &mut Context<Self>) {
        self.search_wait = None;
        let (typed, asked, waits) = match part {
            Part::List => (&self.search, &self.query.search, self.list.loading),
            Part::Subjects => (
                &self.subject_search,
                &self.subject_query.search,
                self.fetching(),
            ),
            Part::Records => (
                &self.source_search,
                &self.source_query.search,
                self.fetching(),
            ),
            Part::Picture | Part::Repeats | Part::Lately | Part::Meaning => return,
        };
        let new = search_words(typed, cx) != *asked;
        if !(new || pressed && !waits) {
            return;
        }
        match part {
            Part::List => self.load(cx),
            // Its box can be left before the typing has rested.
            _ if self.part != part => {}
            Part::Subjects => self.search_subjects(cx),
            Part::Records => self.search_sources(cx),
            Part::Picture | Part::Repeats | Part::Lately | Part::Meaning => {}
        }
    }

    // Where a person is, and the way back.

    /// Whether a detail opens beside the list instead of in its place.
    fn beside(&self) -> bool {
        self.part == Part::List && !self.from_chat && self.width_class.fits_detail_pane()
    }

    /// Whether something stands in the place of `self.part`.
    fn covered(&self) -> bool {
        self.reading.is_some() || (self.open.is_some() && !self.beside())
    }

    /// What was said belongs to what is left now. That a note could not be
    /// saved stays true: its words still wait in the box.
    fn hush(&mut self) {
        self.said
            .take_if(|said| said.spot != Spot::Note || !said.wrong);
    }

    /// Notes how far down the part was that is about to go out of sight.
    fn leave(&mut self) {
        self.reach.set(Reach::Stay);
        if self.covered() || self.from_chat {
            return;
        }
        let part = self.part;
        let at = self.scroll.as_ref().map(ScrollHandle::offset);
        self.left.retain(|(left, _)| *left != part);
        self.left.extend(at.map(|at| (part, at)));
    }

    /// `self.part` is in sight again, where it was left.
    fn return_to_place(&mut self) {
        let found = self.left.iter().position(|(part, _)| *part == self.part);
        let at = found.map(|index| self.left.remove(index).1);
        if let Some(scroll) = &self.scroll {
            scroll.set_offset(at.unwrap_or_default());
        }
    }

    fn to_top(&self) {
        if let Some(scroll) = &self.scroll {
            scroll.set_offset(Point::default());
        }
    }

    /// The whole page again, as it was left.
    fn back_to_page(&mut self, cx: &mut Context<Self>) {
        let was_there = self.part == Part::List && !self.covered() && !self.from_chat;
        self.put_down(cx);
        self.part = Part::List;
        self.open = None;
        self.reading = None;
        self.from_chat = false;
        self.supporting = None;
        self.trail.clear();
        self.nothing_open();
        if !was_there {
            self.return_to_place();
        }
        cx.notify();
    }

    /// Forgets what was opened, and that it was asked for.
    fn nothing_open(&mut self) {
        self.navigation_request = None;
        self.elsewhere = None;
        self.state.detail = None;
        self.state.source = None;
        self.state.error = None;
    }

    /// A part with nothing in it yet takes the place of the page.
    fn enter_part(&mut self, part: Part, window: &mut Window, cx: &mut Context<Self>) {
        self.leave();
        self.put_down(cx);
        self.hush();
        self.open = None;
        self.reading = None;
        self.from_chat = false;
        self.supporting = None;
        self.trail.clear();
        self.nothing_open();
        self.state.subjects = sovra_core::MemorySubjectPage::default();
        self.state.sources = sovra_core::MemorySourcePage::default();
        for search in [&self.subject_search, &self.source_search] {
            search.update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.part = part;
        self.to_top();
        self.page_focus.focus(window, cx);
        cx.notify();
    }

    fn open_part(&mut self, part: Part, window: &mut Window, cx: &mut Context<Self>) {
        self.enter_part(part, window, cx);
        match part {
            Part::Subjects => self.load_subjects(MemorySubjectQuery::default(), cx),
            Part::Records => self.load_sources(MemorySourceQuery::default(), cx),
            Part::List | Part::Picture | Part::Repeats | Part::Lately | Part::Meaning => {}
        }
    }

    /// Opens a detail from the list or the picture.
    fn inspect(&mut self, id: FactId, cx: &mut Context<Self>) {
        self.trail.clear();
        self.step_to(id, cx);
    }

    /// Opens a detail from another one, which the way back leads to.
    fn follow(&mut self, id: FactId, cx: &mut Context<Self>) {
        if let Some(from) = self.open.clone().filter(|from| *from != id) {
            if self.trail.len() == LONGEST_TRAIL {
                self.trail.remove(0);
            }
            self.trail.push(from);
        }
        self.step_to(id, cx);
    }

    fn step_to(&mut self, id: FactId, cx: &mut Context<Self>) {
        self.leave();
        self.put_down(cx);
        self.hush();
        self.expanded_source = None;
        self.more_open = false;
        self.reading = None;
        self.elsewhere = None;
        self.open = Some(id.clone());
        if self.beside() {
            self.reach.set(Reach::IfAbove);
        } else {
            self.to_top();
        }
        self.read(MemoryAction::Inspect(id), cx);
    }

    fn close_detail(&mut self, cx: &mut Context<Self>) {
        if self.from_chat {
            self.back_to_page(cx);
            return;
        }
        let covered = self.covered();
        self.put_down(cx);
        self.hush();
        self.open = None;
        self.trail.clear();
        self.nothing_open();
        if covered {
            self.return_to_place();
        }
        cx.notify();
    }

    /// Reads one original record in the place of what shows.
    fn read_record(&mut self, id: EpisodeId, cx: &mut Context<Self>) {
        self.leave();
        self.put_down(cx);
        self.hush();
        self.open = None;
        self.more_open = false;
        self.elsewhere = None;
        self.reading = Some(id.clone());
        self.to_top();
        self.read(MemoryAction::InspectSource(id), cx);
    }

    fn close_record(&mut self, cx: &mut Context<Self>) {
        self.source_stop = None;
        self.hush();
        self.reading = None;
        self.nothing_open();
        self.return_to_place();
        if self.part == Part::Records && std::mem::take(&mut self.records_changed) {
            self.load_sources(self.source_query.clone(), cx);
        }
        cx.notify();
    }

    /// Closes the one thing Escape is for: a question, then what is being
    /// written, then what is open. Words that were typed are kept.
    fn close_what_is_open(&mut self, cx: &mut Context<Self>) -> bool {
        if self.dropping {
            self.dropping = false;
        } else if self.removing.take().is_some() || self.source_stop.take().is_some() {
        } else if self.editing.is_some() || self.sharing.is_some() {
            self.put_down(cx);
        } else if self.choosing && self.part == Part::Meaning {
            self.choosing = false;
        } else if self.from_chat {
            return false;
        } else if self.reading.is_some() {
            self.close_record(cx);
        } else if self.open.is_some() {
            self.close_detail(cx);
        } else if self.part != Part::List {
            self.back_to_page(cx);
        } else {
            return false;
        }
        cx.notify();
        true
    }

    /// Puts aside what is half done. Nothing typed is lost: it is there again
    /// when the same detail is opened.
    fn put_down(&mut self, cx: &mut Context<Self>) {
        if let Some(editing) = self.editing.take() {
            let now = self
                .filling
                .take()
                .unwrap_or_else(|| self.correction.read(cx).value().to_string());
            if now.trim().is_empty() || now.trim() == editing.was.trim() {
                self.drafts.remove(&editing.id);
            } else {
                self.drafts.insert(editing.id, now);
            }
        }
        if let Some(id) = self.sharing.take() {
            let words = self.share_draft.read(cx).value().to_string();
            self.share_words.insert(id, words);
        }
        self.dropping = false;
        self.removing = None;
        self.source_stop = None;
    }

    /// Whether `id` has words that were typed and not saved.
    fn unsaved(&self, id: &FactId, cx: &gpui_kit::App) -> bool {
        match &self.editing {
            Some(editing) if editing.id == *id => {
                self.filling.is_some()
                    || self.correction.read(cx).value().trim() != editing.was.trim()
            }
            Some(_) | None => self.drafts.contains_key(id),
        }
    }

    // What the frame asks for.

    /// The page has come on screen. What was half done on it is still there;
    /// otherwise the list is asked for again.
    pub(crate) fn arrive(&mut self, cx: &mut Context<Self>) {
        let half_done = self.editing.is_some()
            || self.removing.is_some()
            || self.source_stop.is_some()
            || self.sharing.is_some();
        if half_done && !self.from_chat {
            self.refresh(cx);
            return;
        }
        self.left.clear();
        self.back_to_page(cx);
        self.load(cx);
    }

    /// Shows one saved detail, chosen somewhere else on Knowledge.
    pub(crate) fn see(&mut self, id: FactId, cx: &mut Context<Self>) {
        self.inspect(id, cx);
    }

    /// Puts the cursor in the box for a detail in the person's own words. What
    /// was begun there before is kept.
    pub(crate) fn begin_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.back_to_page(cx);
        self.unsay(Spot::Note, cx);
        self.note.update(cx, |note, cx| note.focus(window, cx));
        cx.notify();
    }

    pub(crate) fn source_only(&self) -> bool {
        self.from_chat
    }

    pub(crate) fn open_source(&mut self, action: MemoryAction, cx: &mut Context<Self>) {
        self.put_down(cx);
        self.hush();
        self.supporting = None;
        self.trail.clear();
        self.left.clear();
        self.expanded_source = None;
        self.more_open = false;
        self.part = Part::List;
        self.nothing_open();
        (self.open, self.reading) = match &action {
            MemoryAction::Inspect(id) => (Some(id.clone()), None),
            MemoryAction::InspectSource(id) => (None, Some(id.clone())),
            _ => (None, None),
        };
        self.from_chat = self.open.is_some() || self.reading.is_some();
        self.read(action, cx);
    }

    pub(crate) fn captured(
        &mut self,
        job: &sovra_core::MemoryJob,
        visible: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(result) = job.result_label() {
            self.capture.result = Some(result);
            cx.notify();
        }
        if job.state == sovra_core::MemoryJobState::Complete && !job.fact_ids.is_empty() {
            self.capture.new_details = true;
        }
        self.capture_activity(visible, cx);
    }

    pub(crate) fn capture_activity(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.capture.dirty = true;
        self.refresh_captured(visible, cx);
        cx.notify();
    }

    pub(crate) fn refresh_captured(&mut self, visible: bool, cx: &mut Context<Self>) {
        // What is open beside the list, and what is being written, stays as it
        // is. A background save must only not turn the page under a reader,
        // or look for words that are still being typed.
        if (self.capture.new_details || self.capture.dirty)
            && visible
            && !self.from_chat
            && !self.list.loading
            // A repeat check being read is not thrown away by a background save.
            && self.duplicates.is_none()
            && self.query.before.is_none()
            && search_words(&self.search, cx) == self.query.search
        {
            self.refresh(cx);
        }
    }

    pub(crate) fn apply_semantic(&mut self, status: &MemorySemanticStatus, cx: &mut Context<Self>) {
        self.changes.semantic.apply(status);
        cx.notify();
    }

    // What the store answers.

    /// Says whether the page is to be read from its start: what was asked for
    /// has taken the place of all of it. A late answer never moves the page.
    pub(crate) fn apply(&mut self, event: &MemoryReviewEvent, cx: &mut Context<Self>) -> bool {
        if self.list.apply(event) {
            if event.result.is_ok() {
                self.took_list(cx);
            }
        } else if self.changes.apply(event) {
            self.changes.error = None;
            self.took_change(&event.result, cx);
        } else if self.check.apply(event) {
            self.took_check();
        } else if self.state.apply(event) {
            let asked_for = self
                .navigation_request
                .take_if(|asked| *asked == event.request_id)
                .is_some();
            if !asked_for && self.open.is_none() && self.reading.is_none() {
                // It was closed before it came.
                self.state.error = None;
            }
            self.take_up_draft();
            cx.notify();
            let beside = self.open.is_some() && self.beside();
            return asked_for && event.result.is_ok() && !beside;
        } else {
            self.changed_by_another(event, cx);
            return false;
        }
        cx.notify();
        false
    }

    /// Something was saved, corrected or removed somewhere else, such as on a
    /// phone. The list follows it when that moves nothing under the reader.
    /// What is being written, and what is said on this page, is not about it.
    fn changed_by_another(&mut self, event: &MemoryReviewEvent, cx: &mut Context<Self>) {
        let it_is_open = match &event.result {
            Ok(MemoryReviewResult::Changed(id)) => self.open.as_ref() == Some(id),
            Ok(MemoryReviewResult::SourceStopped(id)) => {
                self.records_changed = true;
                let comes_from_it = self.state.detail.as_ref().is_some_and(|detail| {
                    self.open.as_ref() == Some(&detail.fact.id)
                        && detail
                            .source
                            .as_ref()
                            .is_some_and(|source| source.id == *id)
                });
                self.reading.as_ref() == Some(id) || comes_from_it
            }
            Ok(
                MemoryReviewResult::Semantics(_)
                | MemoryReviewResult::Page(_)
                | MemoryReviewResult::Subjects(_)
                | MemoryReviewResult::Sources(_)
                | MemoryReviewResult::Detail(_)
                | MemoryReviewResult::Source(_)
                | MemoryReviewResult::Retried(_)
                | MemoryReviewResult::VersionLinked,
            )
            | Err(_) => return,
        };
        self.capture.dirty = true;
        self.capture.elsewhere = true;
        if it_is_open {
            self.elsewhere = Some(Elsewhere::default());
        }
        // A correction is told under the number of the new wording, so whether
        // the open one was meant has to be looked up.
        if let Some(open) = self.open.clone() {
            post(&mut self.check, MemoryAction::Inspect(open), cx);
        }
        cx.notify();
    }

    fn took_check(&mut self) {
        let Some(now) = self.check.detail.take() else {
            return;
        };
        let Some(shown) = self.state.detail.as_ref().filter(|shown| {
            shown.fact.id == now.fact.id && self.open.as_ref() == Some(&now.fact.id)
        }) else {
            return;
        };
        let changed = now.fact.stopped_at != shown.fact.stopped_at
            || now.fact.is_current() != shown.fact.is_current()
            || now.fact.content != shown.fact.content;
        if changed || self.elsewhere.is_some() {
            self.elsewhere = Some(Elsewhere {
                newer: now
                    .neighborhood
                    .connections
                    .iter()
                    .find(|link| link.reason == sovra_core::MemoryConnectionReason::NewerVersion)
                    .map(|link| link.fact.id.clone()),
            });
        }
    }

    /// Opens what is open as it is now. Words that were typed come along.
    fn show_changed(&mut self, cx: &mut Context<Self>) {
        let newer = self.elsewhere.take().and_then(|elsewhere| elsewhere.newer);
        self.hush();
        if let Some(record) = self.reading.clone() {
            self.source_stop = None;
            self.read(MemoryAction::InspectSource(record), cx);
            return;
        }
        let Some(open) = self.open.clone() else {
            return;
        };
        self.put_down(cx);
        let id = newer.unwrap_or_else(|| open.clone());
        if id != open
            && let Some(typed) = self.drafts.remove(&open)
        {
            self.drafts.entry(id.clone()).or_insert(typed);
        }
        self.expanded_source = None;
        self.open = Some(id.clone());
        self.read(MemoryAction::Inspect(id), cx);
    }

    fn took_list(&mut self, cx: &mut Context<Self>) {
        self.listed = true;
        // A check was about the details that showed before.
        self.duplicates = None;
        self.said.take_if(|said| said.spot == Spot::Repeats);
        self.links_sent.clear();
        self.joins_waiting.clear();
        if let Some(sovra_core::MemoryGraphNodeId::Detail(id)) = &self.graph_selection
            && !self.list.page.facts.iter().any(|fact| &fact.id == id)
        {
            self.graph_selection = None;
        }
        // The last detail of an older page was removed: the page before it is
        // where the person was.
        if self.list.page.facts.is_empty()
            && let Some(newer) = self.newer.pop()
        {
            self.query.before = newer;
            self.refresh(cx);
        }
    }

    /// A detail that was being put right opens with the words typed there.
    fn take_up_draft(&mut self) {
        let Some(detail) = &self.state.detail else {
            return;
        };
        let fact = &detail.fact;
        if self.open.as_ref() != Some(&fact.id) || self.editing.is_some() || !fact.is_current() {
            return;
        }
        if let Some(words) = self.drafts.get(&fact.id) {
            self.filling = Some(words.clone());
            self.editing = Some(Editing {
                id: fact.id.clone(),
                was: fact.content.clone(),
                begun_before: true,
            });
        }
    }

    fn took_change(&mut self, result: &Result<MemoryReviewResult, String>, cx: &mut Context<Self>) {
        match result {
            Ok(MemoryReviewResult::Changed(id)) => match self.sent.take() {
                Some(Sent::Note(text)) => {
                    self.note_saved = Some(text);
                    self.say(Spot::Note, "Saved exactly as you wrote it.");
                    self.load(cx);
                }
                Some(Sent::Correction(target, text)) => {
                    self.corrected(&target, id.clone(), &text, cx);
                }
                Some(Sent::Removal(target)) => self.removed(&target, cx),
                Some(_) | None => self.refresh(cx),
            },
            Ok(MemoryReviewResult::SourceStopped(id)) => {
                self.sent = None;
                self.source_stop = None;
                self.records_changed = true;
                let words =
                    "Done. Sovra no longer uses this record, or the details that came from it.";
                if self.reading.as_ref() == Some(id) {
                    self.say(Spot::Record, words);
                    post(&mut self.state, MemoryAction::InspectSource(id.clone()), cx);
                } else {
                    self.say(Spot::List, words);
                }
                self.refresh(cx);
            }
            Ok(MemoryReviewResult::Retried(count)) => {
                self.sent = None;
                let words = match count {
                    0 => {
                        "There is nothing to try again. Messages that wait are read by themselves."
                            .to_owned()
                    }
                    1 => {
                        "1 message will be read again. What comes of it is shown below.".to_owned()
                    }
                    count => format!(
                        "{count} messages will be read again. What comes of it is shown below."
                    ),
                };
                self.say(Spot::Lately, words);
                self.refresh(cx);
            }
            Ok(MemoryReviewResult::VersionLinked) => {
                self.sent = None;
                self.joins_waiting.clear();
                self.say(
                    Spot::Repeats,
                    "Joined. Both stay in your list, and the older one counts as the earlier wording.",
                );
            }
            Ok(
                MemoryReviewResult::Semantics(_)
                | MemoryReviewResult::Page(_)
                | MemoryReviewResult::Subjects(_)
                | MemoryReviewResult::Sources(_)
                | MemoryReviewResult::Detail(_)
                | MemoryReviewResult::Source(_),
            ) => self.sent = None,
            Err(error) => self.refused(error),
        }
    }

    fn corrected(&mut self, target: &FactId, id: FactId, text: &str, cx: &mut Context<Self>) {
        if self.drafts.get(target).is_some_and(|draft| draft == text) {
            self.drafts.remove(target);
        }
        if self
            .editing
            .as_ref()
            .is_some_and(|editing| editing.id == *target)
        {
            self.editing = None;
            self.filling = None;
            self.dropping = false;
        }
        for earlier in &mut self.trail {
            if earlier == target {
                *earlier = id.clone();
            }
        }
        if self.open.as_ref() == Some(target) {
            self.open = Some(id.clone());
            self.say(
                Spot::Detail,
                "Saved. What it said before is kept further down.",
            );
            post(&mut self.state, MemoryAction::Inspect(id), cx);
        } else {
            self.say(Spot::List, "Your correction is saved.");
        }
        self.refresh(cx);
    }

    fn removed(&mut self, target: &FactId, cx: &mut Context<Self>) {
        self.drafts.remove(target);
        self.share_words.remove(target);
        self.trail.retain(|id| id != target);
        if self.open.as_ref() == Some(target) {
            // There is nothing left of it to keep.
            self.editing = None;
            self.filling = None;
            self.close_detail(cx);
        }
        self.say(
            Spot::List,
            format!(
                "Removed. Sovra no longer uses it, or what it was learned from. The words stay on this computer: “{WITH_HISTORY}” shows them. Your chats stay as they are."
            ),
        );
        self.refresh(cx);
    }

    fn refused(&mut self, error: &str) {
        let Some(sent) = self.sent.take() else { return };
        if sent == Sent::Joins {
            // The store kept nothing: the links may be sent again, and pairs
            // shown as joined wait for the person once more.
            self.links_sent.clear();
            let waiting = std::mem::take(&mut self.joins_waiting);
            if let Some(report) = &mut self.duplicates {
                for pair in waiting {
                    report.exact.retain(|exact| exact != &pair);
                    report.near.push(pair);
                }
            }
        }
        // Said where it was pressed, as long as that is still open.
        let open = match &sent {
            Sent::Correction(id, _) | Sent::Removal(id) => self.open.as_ref() == Some(id),
            Sent::StopRecord(id) => self.reading.as_ref() == Some(id),
            Sent::Note(_) | Sent::Retry | Sent::Joins | Sent::SearchHelper => true,
        };
        self.show_said(Said {
            spot: if open { sent.spot() } else { Spot::List },
            words: sent.refused(&plain_reason(error)),
            wrong: true,
        });
    }

    fn say(&mut self, spot: Spot, words: impl Into<String>) {
        self.show_said(Said {
            spot,
            words: words.into(),
            wrong: false,
        });
    }

    /// What could not even be sent, such as an empty box.
    fn say_wrong(&mut self, spot: Spot, words: impl Into<String>, cx: &mut Context<Self>) {
        self.show_said(Said {
            spot,
            words: words.into(),
            wrong: true,
        });
        cx.notify();
    }

    fn show_said(&mut self, said: Said) {
        // What was pressed can have taken a long form with it, and the words
        // would then stand above the page that is in sight. The list is left
        // where it is: there the person looks for the place they were at.
        self.said_waits.set(said.spot != Spot::List);
        self.said = Some(said);
    }

    fn unsay(&mut self, spot: Spot, cx: &mut Context<Self>) {
        if self.said.as_ref().is_some_and(|said| said.spot == spot) {
            self.said = None;
            cx.notify();
        }
    }

    // What the parts are drawn with.

    /// What was done or went wrong here, if this is where it was pressed.
    fn said_at(&self, spot: Spot, cx: &Context<Self>) -> Option<AnyElement> {
        let said = self.said.as_ref().filter(|said| said.spot == spot)?;
        let t = design::tokens(cx);
        let line = if said.wrong {
            parts::problem("memory-action-problem", said.words.clone(), None, cx)
        } else {
            h_flex()
                .w_full()
                .min_w_0()
                .items_start()
                .gap(t.space.small)
                .child(
                    Icon::new(IconName::CircleCheck)
                        .size(t.board.icon)
                        .flex_shrink_0()
                        .text_color(cx.theme().success),
                )
                .child(div().flex_1().min_w_0().child(Self::status_line(
                    "memory-action-notice",
                    said.words.clone(),
                    cx,
                )))
                .into_any_element()
        };
        Some(
            div()
                .relative()
                .w_full()
                .min_w_0()
                .child(self.said_probe(cx))
                .child(line)
                .into_any_element(),
        )
    }

    /// Brings what was just said into sight, once.
    fn said_probe(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let waits = self.said_waits.clone();
        let scroll = self.scroll.clone();
        let view = cx.entity_id();
        canvas(
            move |bounds, window, _| {
                let Some(scroll) = scroll.filter(|_| waits.replace(false)) else {
                    return;
                };
                let pane = scroll.bounds();
                let by = if bounds.top() < pane.top() {
                    pane.top() - bounds.top()
                } else if bounds.bottom() > pane.bottom() {
                    (pane.bottom() - bounds.bottom()).max(pane.top() - bounds.top())
                } else {
                    return;
                };
                let mut at = scroll.offset();
                at.y += by;
                scroll.set_offset(at);
                // This frame is laid out already; the next one shows it.
                window.on_next_frame(move |_, cx| cx.notify(view));
            },
            |_, (), _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    /// A quiet line a screen reader says when it changes: how many there are,
    /// or that something is being looked for.
    fn status_line(
        id: impl Into<gpui_kit::ElementId>,
        words: impl Into<SharedString>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let words = words.into();
        design::announced(
            div()
                .id(id)
                .test_support()
                .role(Role::Status)
                .aria_label(words.clone()),
        )
        .w_full()
        .min_w_0()
        .whitespace_normal()
        .sovra_text(TextRole::Detail, cx)
        .text_color(t.text_secondary)
        .child(design::paragraph(words))
        .into_any_element()
    }

    /// The way back from what took the place of something, then its name.
    fn head(
        back: Vec<Button>,
        title_id: &'static str,
        title: impl Into<SharedString>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let title = title.into();
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .when(!back.is_empty(), |head| {
                head.child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .gap(t.space.medium)
                        .children(back.into_iter().map(design::in_sight)),
                )
            })
            .child(
                div()
                    .id(title_id)
                    .test_support()
                    .role(Role::Heading)
                    .aria_label(title.clone())
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Title, cx)
                    .child(title),
            )
            .into_any_element()
    }

    /// A press with an arrow that leads back.
    fn back(id: &'static str, words: &'static str, cx: &Context<Self>) -> Button {
        design::text_button(id, words, cx)
            .mx_0()
            .icon(IconName::ChevronLeft)
    }

    /// The way back to the whole page from a part of it.
    fn back_to_all(id: &'static str, cx: &mut Context<Self>) -> Button {
        Self::back(id, Part::List.way_back(), cx)
            .on_click(cx.listener(|view, _, _, cx| view.back_to_page(cx)))
    }

    /// Something that happened by itself, with the one thing to do about it.
    fn tells(
        id: &'static str,
        words: &'static str,
        press: Button,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        v_flex()
            .w_full()
            .min_w_0()
            .items_start()
            .gap(t.space.compact)
            .child(Self::status_line(id, words, cx))
            .child(design::in_sight(press))
            .into_any_element()
    }

    /// What is open was changed on a phone, or elsewhere in Sovra. Its words
    /// stay as they are until the person asks for the new ones.
    fn changed_elsewhere(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.elsewhere.as_ref()?;
        let show = Self::quiet_press("memory-show-changed", "Show the newest", cx)
            .on_click(cx.listener(|view, _, _, cx| view.show_changed(cx)));
        Some(Self::tells(
            "memory-changed-elsewhere",
            "This was changed somewhere else.",
            show,
            cx,
        ))
    }

    /// One press of the quieter kind among others.
    fn quiet_press(id: &'static str, words: impl Into<SharedString>, cx: &Context<Self>) -> Button {
        design::text_button(id, words, cx).mx_0()
    }

    /// What was asked for and did not come, with the way to ask again. What it
    /// stands on has the way back.
    fn not_opened(&self, what: &str, cx: &Context<Self>) -> Option<AnyElement> {
        let error = self.state.error.as_ref()?;
        let retry = self.asked_again()?;
        Some(parts::problem(
            "memory-error",
            format!("{what} could not be opened. {}", plain_reason(error)),
            Some(
                design::in_sight(
                    Self::quiet_press("memory-try-again", "Try again", cx)
                        .on_click(cx.listener(move |view, _, _, cx| view.read(retry.clone(), cx))),
                )
                .into_any_element(),
            ),
            cx,
        ))
    }

    /// The request behind what is on screen.
    fn asked_again(&self) -> Option<MemoryAction> {
        if let Some(id) = &self.reading {
            return Some(MemoryAction::InspectSource(id.clone()));
        }
        if let Some(id) = &self.open {
            return Some(MemoryAction::Inspect(id.clone()));
        }
        match self.part {
            Part::Subjects => Some(MemoryAction::ListSubjects(self.subject_query.clone())),
            Part::Records => Some(MemoryAction::ListSources(self.source_query.clone())),
            Part::List | Part::Picture | Part::Repeats | Part::Lately | Part::Meaning => None,
        }
    }

    /// A part with its name and the one way back over it.
    fn part_page(&self, inside: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let back = Self::back_to_all(
            if self.part == Part::Subjects {
                "memory-subjects-close"
            } else {
                "memory-part-close"
            },
            cx,
        );
        v_flex()
            .id("memory-part")
            .test_support()
            .role(Role::Group)
            .aria_label(self.part.title())
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .child(Self::head(
                vec![back],
                "memory-part-title",
                self.part.title(),
                cx,
            ))
            .child(inside)
            .into_any_element()
    }

    /// Notes where the list is drawn and brings it into sight when that was
    /// asked for. It lies in the list's own ground.
    fn list_probe(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let reach = self.reach.clone();
        let scroll = self.scroll.clone();
        let view = cx.entity_id();
        canvas(
            move |bounds, window, _| {
                let wanted = reach.replace(Reach::Stay);
                let Some(scroll) = scroll.filter(|_| wanted != Reach::Stay) else {
                    return;
                };
                let off = scroll.bounds().top() - bounds.top();
                if wanted == Reach::IfAbove && off <= Pixels::ZERO {
                    return;
                }
                let mut at = scroll.offset();
                at.y += off;
                scroll.set_offset(at);
                // This frame is laid out already; the next one shows it.
                window.on_next_frame(move |_, cx| cx.notify(view));
            },
            |_, (), _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}

impl Render for MemoryView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = design::tokens(cx);
        if let Some(words) = self.filling.take() {
            self.correction
                .update(cx, |input, cx| input.set_value(words, window, cx));
        }
        if let Some(saved) = self.note_saved.take()
            && self.note.read(cx).value().as_ref() == saved
        {
            self.note
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        let inside = if self.reading.is_some() {
            self.record_page(cx)
        } else if self.covered() {
            self.detail_pane(false, cx)
        } else {
            match self.part {
                Part::List => self.main_page(cx),
                Part::Subjects => {
                    let inside = self.subject_directory(cx).into_any_element();
                    self.part_page(inside, cx)
                }
                Part::Records => self.source_library(cx).into_any_element(),
                Part::Picture => {
                    let inside = self.memory_picture(window, cx).into_any_element();
                    self.part_page(inside, cx)
                }
                Part::Repeats => {
                    let inside = self.duplicate_check(cx).into_any_element();
                    self.part_page(inside, cx)
                }
                Part::Lately => {
                    let inside = self.learned_lately(cx).into_any_element();
                    self.part_page(inside, cx)
                }
                Part::Meaning => {
                    let inside = self.semantic_controls(cx).into_any_element();
                    self.part_page(inside, cx)
                }
            }
        };
        v_flex()
            .id("memory-browser")
            .test_support()
            .track_focus(&self.page_focus)
            .tab_stop(false)
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .relative()
            .gap(t.space.large)
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape"
                    && !event.keystroke.modifiers.modified()
                    && view.close_what_is_open(cx)
                {
                    cx.stop_propagation();
                }
            }))
            .child(design::width_probe(cx, |view| &mut view.width_class))
            .child(inside)
    }
}

#[cfg(test)]
mod tests;
