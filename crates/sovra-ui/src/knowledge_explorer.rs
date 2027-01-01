//! The search of Knowledge: one box that finds things while a person types, in
//! what Sovra knows about them, their folders, people, projects and saved work.
//!
//! What was found stays until newer results are there, whatever happens
//! meanwhile. Only what Sovra knows about the person leaves at once, when it may
//! no longer be shown.

mod map;
mod opened;
mod options;
mod results;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::time::Duration;

use crate::{
    RuntimeClient,
    design::{self, SovraStyled as _, Surface, TextRole, WidthClass},
    knowledge_view::KnowledgePlace,
    projects_view::parts,
    shell::Shell,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    Disableable as _, Icon, Sizable as _, h_flex,
    input::{Input, InputEvent, InputState, TextareaState},
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Task, TestSupportExt as _, Window, div, prelude::FluentBuilder as _,
};
use sovra_core::{
    Command, Event, MemoryEvent, MemoryReviewResult, MemoryStatus, PeopleBook,
    artifacts::ArtifactEvent,
    file_index::{IndexEvent, IndexStatus, IndexedRoot},
    knowledge_analysis::{AnalysisOptions, Citation, Exploration, ExploreRequest, Language},
    knowledge_search::{self, Found, FoundAt, FoundGroup},
    projects::ProjectEvent,
};

pub(crate) use options::options_panel;
pub(crate) use results::results;

/// How long after the last letter a search starts.
const AFTER_TYPING: Duration = Duration::from_millis(300);
/// How long the home page waits for the first answer before it gives way. Most
/// answers are there sooner, and the page then changes once and not twice.
const PATIENCE: Duration = Duration::from_millis(500);
/// Most bytes a search may have.
const LONGEST: usize = 2048;

/// Search options fold away; the rules for experts fold inside them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Options {
    Closed,
    Open,
    Expert,
}

/// A search that is under way. An answer to any other one is dropped.
struct Pending {
    id: u64,
    words: String,
    /// Who of the people it names, looked up when it was asked.
    people: PeopleBook,
    /// Something it may have read already has changed since it was asked.
    changed: bool,
    /// What Sovra knows about the person may not be shown any more.
    without_you: bool,
    /// It was asked again by itself, and is not a second time.
    again: bool,
}

/// What a search found, as it is on screen.
struct Shown {
    words: String,
    people: PeopleBook,
    report: Exploration,
    found: Vec<Found>,
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts about what is on the page"
)]
pub(crate) struct ExplorerView {
    query: Entity<InputState>,
    rules: Entity<TextareaState>,
    _typed: [Subscription; 2],
    options: Options,
    language: Language,
    window_seconds: u32,
    sequence: u64,
    /// The wait after a letter or for an answer. Dropping it ends it.
    wait: Option<Task<()>>,
    pending: Option<Pending>,
    /// The results have the page. Only an empty box gives it back.
    open: bool,
    /// Why the last search did not finish.
    problem: Option<String>,
    shown: Option<Shown>,
    /// Something has changed since these results were found.
    changed: bool,
    filter: Option<FoundGroup>,
    /// Which of what was found is open, as its place in the list.
    opened: Option<usize>,
    /// Long wording is open in full.
    whole: bool,
    /// How far down the page the open one starts, beside a list that had been
    /// scrolled when it was opened.
    beside_from: Pixels,
    /// The line that was just opened is brought into sight once.
    bring: std::rc::Rc<std::cell::Cell<bool>>,
    analysis_open: bool,
    map: map::Matches,
    /// When each folder was last read through, as far as was heard.
    folders: BTreeMap<String, (IndexStatus, Option<u64>)>,
    /// Room across the results.
    room: WidthClass,
    /// Where the search box and the list are drawn.
    box_at: design::Spot,
    list_at: design::Spot,
    /// Goes before the first line, so that the keyboard can come to it.
    list_focus: FocusHandle,
    pub(crate) reading_personal_source: bool,
}

impl ExplorerView {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let query = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Find anything: a receipt, a birthday, a decision…")
        });
        let rules = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 12)
                .placeholder("{\"mask_radius\": 2}")
        });
        let typed = [
            cx.subscribe_in(
                &query,
                window,
                |shell, _, event: &InputEvent, _, cx| match event {
                    InputEvent::Change => shell.search_words_changed(cx),
                    // A second press while the answer is on its way would only
                    // start the same search over.
                    InputEvent::PressEnter { .. } if shell.explorer.asks_already(cx) => {}
                    InputEvent::PressEnter { .. } => shell.explore_sources(cx),
                    InputEvent::Focus | InputEvent::Blur => {}
                },
            ),
            cx.subscribe_in(&rules, window, |shell, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    shell.search_rules_changed(cx);
                }
            }),
        ];
        Self {
            query,
            rules,
            _typed: typed,
            options: Options::Closed,
            language: Language::English,
            window_seconds: 86_400,
            sequence: 0,
            wait: None,
            pending: None,
            open: false,
            problem: None,
            shown: None,
            changed: false,
            filter: None,
            opened: None,
            whole: false,
            beside_from: Pixels::ZERO,
            bring: std::rc::Rc::default(),
            analysis_open: false,
            map: map::Matches::default(),
            folders: BTreeMap::new(),
            room: WidthClass::Compact,
            box_at: design::Spot::default(),
            list_at: design::Spot::default(),
            list_focus: cx.focus_handle(),
            reading_personal_source: false,
        }
    }

    fn words(&self, cx: &App) -> String {
        self.query.read(cx).value().trim().to_owned()
    }

    /// What is in the box is being searched for at this moment.
    fn asks_already(&self, cx: &App) -> bool {
        let words = self.words(cx);
        self.pending
            .as_ref()
            .is_some_and(|pending| pending.words == words)
    }

    /// Takes in what happens elsewhere. Says whether the search that was running
    /// has to be asked again, because what it read changed while it ran.
    fn observe(&mut self, event: &Event) -> Option<String> {
        if let Event::Explored { request_id, result } = event {
            return self.answered(*request_id, result);
        }
        let changed = match event {
            Event::Projects(ProjectEvent::Changed(_) | ProjectEvent::Loaded(_))
            | Event::Artifacts(ArtifactEvent::Saved(_) | ArtifactEvent::Deleted { .. }) => true,
            Event::FileIndex(IndexEvent::Roots(roots)) => self.folders_are(roots),
            Event::FileIndex(IndexEvent::Progress(root)) => self.folder_is(root),
            Event::Memory(MemoryEvent::Status(
                MemoryStatus::Paused | MemoryStatus::Unavailable,
            )) => self.you_leave(),
            Event::Memory(MemoryEvent::Review(event))
                if matches!(
                    event.result,
                    Ok(MemoryReviewResult::Changed(_) | MemoryReviewResult::SourceStopped(_))
                ) =>
            {
                // Which detail it was cannot be told from here, and one that was
                // removed must not stay on screen.
                self.you_leave();
                true
            }
            _ => false,
        };
        if changed {
            if let Some(pending) = &mut self.pending {
                pending.changed = true;
            }
            self.changed |= self.shown.is_some();
        }
        None
    }

    fn answered(&mut self, id: u64, result: &Result<Exploration, String>) -> Option<String> {
        let pending = self.pending.take_if(|pending| pending.id == id)?;
        self.wait = None;
        match result {
            Ok(report) => {
                let report = if pending.without_you {
                    knowledge_search::without_you(report)
                } else {
                    report.clone()
                };
                let was = self
                    .opened
                    .and_then(|place| self.shown.as_ref()?.found.get(place))
                    .cloned();
                self.show(pending.words, pending.people, report, was.as_ref());
                self.changed = pending.changed;
                self.problem = None;
                self.open = true;
            }
            Err(_) if pending.changed && !pending.again => return Some(pending.words),
            Err(message) => {
                self.problem = Some(format!("The search did not finish. {message}"));
                self.open = true;
            }
        }
        None
    }

    /// Puts a report on screen. `was`, the result that was open, stays open if it
    /// is still there.
    fn show(
        &mut self,
        words: String,
        people: PeopleBook,
        report: Exploration,
        was: Option<&Found>,
    ) {
        let found = knowledge_search::found(&words, &report, &people);
        self.opened = was.and_then(|was| {
            let place = |same_words: bool| {
                found.iter().position(|one| {
                    one.at == was.at
                        && one.title == was.title
                        && (!same_words || one.words == was.words)
                })
            };
            // A project can be found at several places in it.
            place(true).or_else(|| place(false))
        });
        if self.opened.is_none() {
            self.whole = false;
        }
        self.map = map::Matches::of(&report);
        self.shown = Some(Shown {
            words,
            people,
            report,
            found,
        });
    }

    /// What Sovra knows about the person is taken off the screen, now and out of
    /// an answer that is on its way. Says whether anything was there.
    fn you_leave(&mut self) -> bool {
        if let Some(pending) = &mut self.pending {
            pending.without_you = true;
            pending.changed = true;
        }
        let about_you = |one: &Found| one.group == FoundGroup::AboutYou;
        let Some(shown) = self
            .shown
            .take_if(|shown| shown.found.iter().any(about_you))
        else {
            return false;
        };
        let was = self
            .opened
            .and_then(|place| shown.found.get(place))
            .filter(|one| !about_you(one));
        let report = knowledge_search::without_you(&shown.report);
        self.show(shown.words, shown.people, report, was);
        true
    }

    /// Every folder there is now. Says whether one came, went or has been read
    /// through since the last time.
    fn folders_are(&mut self, roots: &[IndexedRoot]) -> bool {
        let before = self.folders.len();
        self.folders
            .retain(|id, _| roots.iter().any(|root| root.id == *id));
        let gone = self.folders.len() != before;
        roots
            .iter()
            .fold(gone, |changed, root| self.folder_is(root) || changed)
    }

    fn folder_is(&mut self, root: &IndexedRoot) -> bool {
        match root.status {
            // What it will hold is not known yet.
            IndexStatus::Pending | IndexStatus::Scanning => false,
            IndexStatus::Ready
            | IndexStatus::Cancelled
            | IndexStatus::Interrupted
            | IndexStatus::Failed => {
                let now = (root.status, root.completed_at);
                self.folders.insert(root.id.clone(), now) != Some(now)
            }
        }
    }

    /// The group the list is kept to. One that has nothing this time does not
    /// hide the rest, and is there again when something in it is found.
    fn kept_to(&self) -> Option<FoundGroup> {
        let found = &self.shown.as_ref()?.found;
        self.filter
            .filter(|group| found.iter().any(|one| one.group == *group))
    }
}

impl Shell {
    /// Opens Knowledge with `words` already searched for. Without words it
    /// stands at the empty search box.
    pub(crate) fn find_in_knowledge(
        &mut self,
        words: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_tab(sovra_core::NavTab::Knowledge, cx);
        self.open_knowledge(KnowledgePlace::Home, cx);
        let words = words.trim().to_owned();
        let asked = !words.is_empty();
        self.explorer.query.update(cx, |query, cx| {
            if asked {
                query.set_value(words, window, cx);
            }
            query.focus(window, cx);
        });
        if asked {
            // Nobody was reading the home page, so the results have it at once.
            self.explorer.open = true;
            self.explore_sources(cx);
        }
    }

    /// Searches for what is in the box, now. With nothing in it nothing happens.
    pub(crate) fn explore_sources(&mut self, cx: &mut Context<Self>) {
        self.search_now(false, cx);
    }

    fn search_now(&mut self, again: bool, cx: &mut Context<Self>) {
        let words = self.explorer.words(cx);
        self.explorer.wait = None;
        if words.is_empty() {
            return;
        }
        // Newer words start at the top. The same ones keep the place.
        if self
            .explorer
            .shown
            .as_ref()
            .is_some_and(|shown| shown.words != words)
        {
            self.back_to_top_of(KnowledgePlace::Home);
            self.explorer.beside_from = Pixels::ZERO;
        }
        let people = knowledge_search::people_for(&words, &self.workspace().connections.people);
        let options = self.explorer.options_in_use(cx);
        let view = &mut self.explorer;
        view.sequence = view.sequence.wrapping_add(1);
        view.pending = None;
        if words.len() > LONGEST {
            view.open = true;
            view.problem =
                Some("That is too long to search for. Use a question or a few words.".into());
            cx.notify();
            return;
        }
        let sent = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Explore(ExploreRequest {
                id: view.sequence,
                query: words.clone(),
                options,
            }));
        match sent {
            Ok(()) => {
                view.problem = None;
                view.pending = Some(Pending {
                    id: view.sequence,
                    words,
                    people,
                    changed: false,
                    without_you: false,
                    again,
                });
                if !view.open {
                    view.wait = Some(cx.spawn(async move |shell, cx| {
                        cx.background_executor().timer(PATIENCE).await;
                        let _ = shell.update(cx, |shell, cx| {
                            shell.explorer.open = true;
                            cx.notify();
                        });
                    }));
                }
            }
            Err(error) => {
                view.open = true;
                view.problem = Some(format!("The search did not start. {error}"));
            }
        }
        cx.notify();
    }

    /// Takes in an event for the search, and asks again by itself when what a
    /// running search read has changed under it.
    pub(crate) fn observe_search(&mut self, event: &Event, cx: &mut Context<Self>) {
        let again = self.explorer.observe(event);
        if again.is_some_and(|words| words == self.explorer.words(cx)) {
            self.search_now(true, cx);
        }
    }

    fn search_words_changed(&mut self, cx: &mut Context<Self>) {
        let words = self.explorer.words(cx);
        if words.is_empty() {
            self.leave_search(cx);
            return;
        }
        let view = &mut self.explorer;
        // A space more asks for nothing new.
        let asked = match &view.pending {
            Some(pending) => pending.words == words,
            None => {
                view.problem.is_none()
                    && view
                        .shown
                        .as_ref()
                        .is_some_and(|shown| shown.words == words)
            }
        };
        if asked {
            if view.pending.is_none() {
                view.wait = None;
            }
        } else {
            // What is on its way answers other words.
            view.pending = None;
            self.search_soon(cx);
        }
        cx.notify();
    }

    /// Searches once nothing has been typed for a moment.
    fn search_soon(&mut self, cx: &mut Context<Self>) {
        self.explorer.wait = Some(cx.spawn(async move |shell, cx| {
            cx.background_executor().timer(AFTER_TYPING).await;
            // The window may be gone, and then nobody waits for it.
            let _ = shell.update(cx, |shell, cx| shell.search_now(false, cx));
        }));
    }

    /// The box is empty: the home page is back, and the next search starts
    /// with nothing chosen.
    fn leave_search(&mut self, cx: &mut Context<Self>) {
        let view = &mut self.explorer;
        view.wait = None;
        view.pending = None;
        view.problem = None;
        view.shown = None;
        view.changed = false;
        view.filter = None;
        view.opened = None;
        view.whole = false;
        view.analysis_open = false;
        if std::mem::take(&mut view.open) {
            self.back_to_top_of(KnowledgePlace::Home);
        }
        cx.notify();
    }

    /// Closes the last thing that was opened: a result, then the options, then
    /// the search itself. Says whether there was any.
    fn close_in_search(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let view = &mut self.explorer;
        if view.opened.take().is_some() {
            view.whole = false;
            cx.notify();
            return true;
        }
        if !view.query.read(cx).value().is_empty() {
            view.query.update(cx, |query, cx| {
                query.set_value("", window, cx);
                query.focus(window, cx);
            });
            self.leave_search(cx);
            return true;
        }
        if view.options != Options::Closed {
            view.options = Options::Closed;
            cx.notify();
            return true;
        }
        false
    }

    /// The keyboard goes from the search box to the first thing that was found.
    fn go_into_results(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !searching(self, cx)
            || self
                .explorer
                .shown
                .as_ref()
                .is_none_or(|shown| shown.found.is_empty())
        {
            return false;
        }
        self.explorer.list_focus.focus(window, cx);
        window.focus_next(cx);
        true
    }
}

/// Whether something is being searched for. What was found takes the place of
/// the home page until the box is empty again.
pub(crate) fn searching(shell: &Shell, cx: &App) -> bool {
    shell.explorer.open && !shell.explorer.words(cx).is_empty()
}

/// The one search box of Knowledge. It stands on the glass the page gives it.
pub(crate) fn search_box(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let view = &shell.explorer;
    let t = design::tokens(cx);
    // The box itself says that it is looking, whatever is under it.
    let sign = if view.pending.is_some() {
        design::spinner(Icon::new(IconName::LoaderCircle).small())
    } else {
        Icon::new(IconName::Search).small().into_any_element()
    };
    h_flex()
        .id("knowledge-explorer")
        .test_support()
        .relative()
        .w_full()
        .min_w_0()
        .items_center()
        .gap(t.space.small)
        .capture_action(cx.listener(
            |shell, _: &gpui_kit::component::input::MoveDown, window, cx| {
                if shell.go_into_results(window, cx) {
                    cx.stop_propagation();
                }
            },
        ))
        .capture_action(cx.listener(
            |shell, _: &gpui_kit::component::input::Escape, window, cx| {
                if shell.close_in_search(window, cx) {
                    cx.stop_propagation();
                }
            },
        ))
        .child(view.box_at.probe())
        .child(
            div().flex_1().min_w_0().child(
                Input::new(&view.query)
                    .id("explore-query")
                    .prefix(sign)
                    .cleanable(true)
                    .aria_label("Find anything in Knowledge"),
            ),
        )
        .child(
            design::quiet_icon_button(
                "explore-settings",
                IconName::SlidersHorizontal,
                "Search options",
                cx,
            )
            .toggled(view.options != Options::Closed)
            .on_click(cx.listener(|shell, _, _, cx| {
                shell.explorer.options = match shell.explorer.options {
                    Options::Closed => Options::Open,
                    Options::Open | Options::Expert => Options::Closed,
                };
                // The panel stands at the top of the page.
                if shell.explorer.options != Options::Closed {
                    shell.back_to_top_of(KnowledgePlace::Home);
                }
                cx.notify();
            })),
        )
}
