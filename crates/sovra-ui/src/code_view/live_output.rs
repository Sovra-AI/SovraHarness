//! The project's own page, live beside the conversation: Run starts it, this pane shows
//! how that goes and then the page itself (`docs/code-tab.md`, *See your project
//! running*).
//!
//! The runtime owns the program and says how it goes; this only keeps what a person
//! chose to look at. The pane opens by itself where it takes nothing away from them.
//! [`CodeView::live_pane`] is the pane, [`CodeView::run_controls`] the button that starts
//! or shows it, and [`CodeView::live_note`] its line in the conversation.

mod page;

use std::collections::BTreeMap;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Selectable as _, button::ButtonVariants as _, h_flex,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, Role, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, div,
};
use sovra_core::code::live_output::{
    Failure, LiveCommand, LiveOutput, LivePhase, LiveRun, PageAddress, RunPlan, StartedBy, Stopped,
};
use sovra_core::code::run::RunKind;
use sovra_core::code::{CodeCommand, CodeSessionSummary, CodeState};

use super::{CodeView, Front, Page, Strip};
use crate::design::{self, PageWidth, SovraStyled as _, Surface, TextRole};
use crate::remote_control_view::{decline_phone_action, is_remote_input};
use page::LivePage;

/// Pages kept open at once. Each is a browser of its own; the one looked at longest ago
/// closes first and opens again when it is asked for.
const MAX_PAGES: usize = 3;
/// The size a start's terminal has until somebody opens it.
const COLS: u16 = 100;
const ROWS: u16 = 30;

/// What each session's pane shows.
pub(super) struct LivePanes {
    panes: BTreeMap<String, Pane>,
    /// The pane's own width.
    width_class: design::WidthClass,
    /// Nothing of Sovra's is drawn over the Code page.
    uncovered: bool,
    /// The session whose pane was in the last frame.
    drawn: Option<String>,
    /// Counts looks, to know which page was looked at longest ago.
    looks: u64,
    /// `/see-it-running` asked for the pane before a session was there.
    wanted: bool,
    /// What was last asked for here came from a paired phone, so nobody may be sitting
    /// at this window.
    by_phone: bool,
}

impl Default for LivePanes {
    fn default() -> Self {
        Self {
            panes: BTreeMap::new(),
            // Smallest first: the probe widens it on the first frame.
            width_class: design::WidthClass::Compact,
            uncovered: true,
            drawn: None,
            looks: 0,
            wanted: false,
            by_phone: false,
        }
    }
}

/// Whether a pane is open, and who opened or closed it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Place {
    #[default]
    Closed,
    /// The person closed or hid it: it stays so until they ask for it.
    Dismissed,
    /// Open by itself, so it goes before it would cover the conversation.
    CameUp,
    /// Open because the person asked for it.
    Asked,
    /// The person gave it all the room, although the conversation would fit too.
    Full,
}

#[derive(Default)]
struct Pane {
    place: Place,
    width: PageWidth,
    /// The page, and the start it belongs to.
    page: Option<(u64, Entity<LivePage>)>,
    looked: u64,
    /// Run was pressed and nothing is heard yet: the start known then, 0 for none.
    pressed: Option<u64>,
    /// The start whose page could open by itself when it was last heard of.
    answering: Option<u64>,
    /// The address the person pressed a button for, when somebody else named it.
    agreed: Option<PageAddress>,
}

impl Pane {
    fn shown(&self) -> bool {
        match self.place {
            Place::Closed | Place::Dismissed => false,
            Place::CameUp | Place::Asked | Place::Full => true,
        }
    }

    /// Makes room for something beside it.
    fn share(&mut self) {
        if self.place == Place::Full {
            self.place = Place::Asked;
        }
    }

    /// Whether the page of `run` may be opened. An address with more than its server
    /// came from text nobody approved, and opening it can do something: only the
    /// person's press opens that one.
    fn may_open(&self, run: &LiveRun) -> bool {
        run.opens_by_itself()
            || run
                .address()
                .is_some_and(|address| self.agreed.as_ref() == Some(address))
    }
}

impl LivePanes {
    /// Whether this session's pane is open.
    pub(super) fn shown(&self, session_id: &str) -> bool {
        self.panes.get(session_id).is_some_and(Pane::shown)
    }

    /// Whether the pane was given all the room.
    pub(super) fn full(&self, session_id: &str) -> bool {
        self.panes
            .get(session_id)
            .is_some_and(|pane| pane.place == Place::Full)
    }

    /// Closes every page with its window. The projects go on running, and the button
    /// opens a page again.
    pub(super) fn close_all(&mut self, cx: &mut App) {
        for pane in self.panes.values_mut() {
            if pane.shown() {
                pane.place = Place::Closed;
            }
            close(pane, cx);
        }
        self.drawn = None;
    }

    /// Hides or shows the page that is in front now.
    fn settle(&self, cx: &mut App) {
        for (id, pane) in &self.panes {
            if let Some((_, page)) = &pane.page {
                let visible = self.uncovered && self.drawn.as_ref() == Some(id);
                page.update(cx, |page, _| page.set_visible(visible));
            }
        }
    }
}

fn close(pane: &mut Pane, cx: &mut App) {
    if let Some((_, page)) = pane.page.take() {
        page.update(cx, |page, _| page.close());
    }
}

impl CodeView {
    fn live_of(&self, session_id: &str, cx: &App) -> LiveOutput {
        self.shell
            .upgrade()
            .and_then(|shell| shell.read(cx).state.code.live.get(session_id).cloned())
            .unwrap_or_default()
    }

    /// Something was asked for on this page; `said` when it was a message. Work a phone
    /// asked for never opens a page here by itself.
    pub(super) fn live_asked(&mut self, said: bool, cx: &App) {
        let phone = is_remote_input(cx);
        self.live.by_phone = phone || (self.live.by_phone && !said);
    }

    /// The same, from a phone that does not go through this window.
    pub(super) fn live_asked_by_phone(&mut self) {
        self.live.by_phone = true;
    }

    /// Whether the pane of `session_id` can come up beside the conversation without
    /// closing or covering anything the person opened.
    fn live_has_room(&self, session_id: &str, state: &CodeState) -> bool {
        let board = state
            .sessions
            .iter()
            .any(|session| session.id == session_id && session.device.is_some());
        let in_front = !board
            && self.page == Page::Session
            && self.front == Front::Chat
            && state.active.as_deref() == Some(session_id)
            && state.is_here(session_id);
        let file = state
            .files
            .get(session_id)
            .is_some_and(|files| files.active.is_some());
        // The terminal stays where it is, under both.
        let strip = self.panels.strip == Strip::None;
        let columns =
            usize::from(self.rail_open == Some(true)) + usize::from(self.files_open == Some(true));
        let fits = match self.width_class {
            design::WidthClass::Compact | design::WidthClass::Medium => false,
            design::WidthClass::Expanded => columns == 0,
            design::WidthClass::Large => columns <= 1,
            design::WidthClass::ExtraLarge => true,
        };
        in_front && !file && strip && fits
    }

    /// The runtime said how a session's page is doing.
    pub(super) fn live_changed(
        &mut self,
        session_id: &str,
        live: &LiveOutput,
        state: &CodeState,
        cx: &mut Context<Self>,
    ) {
        let room =
            self.live_has_room(session_id, state) && !self.live.by_phone && !is_remote_input(cx);
        let pane = self.live.panes.entry(session_id.to_owned()).or_default();
        let answers = live.run.as_ref().filter(|run| run.opens_by_itself());
        if let Some(run) = answers
            && pane.answering != Some(run.number)
            && room
            && pane.place == Place::Closed
        {
            // Beside the conversation, and the keyboard stays where it is.
            pane.place = Place::CameUp;
            cx.notify();
        }
        pane.answering = answers.map(|run| run.number);
        let number = live.run.as_ref().map_or(0, |run| run.number);
        if live.busy() || pane.pressed.is_some_and(|before| before != number) {
            pane.pressed = None;
        }
        let stays = match (&live.run, &pane.page) {
            (Some(run), Some((of, page))) if run.number == *of => match &run.phase {
                LivePhase::Running { .. } if !pane.may_open(run) => false,
                LivePhase::Running { address } => {
                    // Back after its server started again, perhaps elsewhere.
                    page.update(cx, |page, cx| page.runs_at(address, cx));
                    true
                }
                LivePhase::Starting { .. } => {
                    page.update(cx, |page, _| page.went_away());
                    true
                }
                LivePhase::Stopped { .. } | LivePhase::Failed(_) => false,
            },
            _ => false,
        };
        if live.page().is_none() {
            // A press opens its address once, not again whenever the server is back.
            pane.agreed = None;
        }
        if !stays {
            close(pane, cx);
        }
    }

    /// The session is gone, and its page with it.
    pub(super) fn forget_live(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if let Some(mut pane) = self.live.panes.remove(session_id) {
            close(&mut pane, cx);
        }
    }

    /// Nothing was started after all; the reason is on the page already.
    pub(super) fn live_refused(&mut self) {
        for pane in self.live.panes.values_mut() {
            pane.pressed = None;
        }
    }

    /// Whether Sovra draws nothing over the Code page. A native page covers anything
    /// drawn over it, so it steps aside.
    pub(crate) fn uncover_live(&mut self, uncovered: bool, cx: &mut Context<Self>) {
        if self.live.uncovered != uncovered {
            self.live.uncovered = uncovered;
            self.live.settle(cx);
        }
    }

    /// `/see-it-running` and the Skills page: opens the pane, which says what Run would
    /// start. It starts nothing.
    pub(crate) fn show_live_output(&mut self, cx: &mut Context<Self>) {
        if !decline_phone_action("See your project running on the computer.", cx) {
            self.live.wanted = true;
            cx.notify();
        }
    }

    fn open_wanted_live(&mut self, cx: &mut Context<Self>) {
        if !self.live.wanted {
            return;
        }
        let session = self.active(cx);
        // The shortcut can arrive while the sessions are loading or one is opening.
        let loaded = self
            .shell
            .upgrade()
            .is_some_and(|shell| shell.read(cx).state.code.loaded);
        if self.pending.is_some() && (!loaded || session.is_none()) {
            return;
        }
        self.live.wanted = false;
        if let Some(session) = session {
            self.page = Page::Session;
            self.show_live(&session.id, cx);
        } else {
            self.notice =
                Some("Open a project and a session first. Then press Run to see it here.".into());
        }
    }

    /// Opens the pane of a session. What there is no room for beside it closes.
    fn show_live(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let pane = self.live.panes.entry(session_id.to_owned()).or_default();
        if pane.place != Place::Full {
            pane.place = Place::Asked;
        }
        if self.width_class < design::WidthClass::ExtraLarge {
            self.front = Front::Chat;
            self.rail_open = None;
        }
        if self.width_class < design::WidthClass::Large {
            self.files_open = Some(false);
        }
        if !self.width_class.fits_detail_pane() {
            self.panels.strip = Strip::None;
        }
        cx.notify();
    }

    /// Whether the pane has the whole page, because the person asked for that.
    pub(super) fn live_fills(&self, cx: &App) -> bool {
        self.width_class.fits_detail_pane()
            && self.page == Page::Session
            && self
                .active(cx)
                .is_some_and(|session| self.live.full(&session.id))
    }

    /// Whether the pane is on the page now, not behind something opened since.
    fn live_in_front(&self, session_id: &str) -> bool {
        self.live.shown(session_id)
            && (self.width_class.fits_detail_pane()
                || !(self.rail_open == Some(true)
                    || self.files_open == Some(true)
                    || self.front != Front::Chat))
    }

    /// Before each frame: whatever the person opened since comes first. Pressing Files,
    /// More or a terminal must always show it, so the page makes room.
    pub(super) fn settle_live(&mut self, cx: &mut Context<Self>) {
        self.open_wanted_live(cx);
        let Some(session) = self.active(cx) else {
            return;
        };
        if !self.live.shown(&session.id) {
            return;
        }
        let strip = self.panels.strip != Strip::None;
        let files = self.files_open == Some(true);
        if self.width_class.fits_detail_pane() {
            // Three columns would leave none of them wide enough to use.
            if files && self.width_class < design::WidthClass::Large {
                self.hide_live(&session.id, cx);
            } else if (strip || files || self.front != Front::Chat)
                && let Some(pane) = self.live.panes.get_mut(&session.id)
            {
                pane.share();
            }
        } else if strip {
            self.hide_live(&session.id, cx);
        } else if let Some(pane) = self.live.panes.get_mut(&session.id)
            && pane.place == Place::CameUp
        {
            // The window became smaller; the line with the button takes its place.
            pane.place = Place::Closed;
        }
    }

    fn hide_live(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if let Some(pane) = self.live.panes.get_mut(session_id) {
            pane.place = Place::Dismissed;
        }
        cx.notify();
    }

    /// The person pressed a button that names `address`.
    fn open_named(
        &mut self,
        session_id: &str,
        address: Option<PageAddress>,
        cx: &mut Context<Self>,
    ) {
        if decline_phone_action("See your project running on the computer.", cx) {
            return;
        }
        self.show_live(session_id, cx);
        if let Some(pane) = self.live.panes.get_mut(session_id) {
            pane.agreed = address;
        }
    }

    /// Esc: the conversation comes back when the pane covers it.
    pub(super) fn leave_live(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(session) = self.active(cx).filter(|_| self.page == Page::Session) else {
            return false;
        };
        if self.live.full(&session.id) && self.width_class.fits_detail_pane() {
            if let Some(pane) = self.live.panes.get_mut(&session.id) {
                pane.share();
            }
            return true;
        }
        let covers = self.live_in_front(&session.id) && !self.width_class.fits_detail_pane();
        if covers {
            self.hide_live(&session.id, cx);
        }
        covers
    }

    /// Run was pressed by the person at this computer, who has read `plan`.
    fn start_live(&mut self, session_id: &str, plan: RunPlan, cx: &mut Context<Self>) {
        if decline_phone_action("Start your project on the computer.", cx) {
            return;
        }
        self.notice = None;
        let known = self.live_of(session_id, cx).run.map_or(0, |run| run.number);
        self.show_live(session_id, cx);
        if let Some(pane) = self.live.panes.get_mut(session_id) {
            pane.pressed = Some(known);
        }
        self.dispatch(
            CodeCommand::Live(LiveCommand::Start {
                session_id: session_id.to_owned(),
                plan,
                cols: COLS,
                rows: ROWS,
            }),
            cx,
        );
    }

    /// Run, or **See it running** once there is something to see.
    pub(super) fn run_controls(
        &self,
        session: &CodeSessionSummary,
        kind: Option<RunKind>,
        compact: bool,
        running: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let board = session.device.is_some();
        let live = self.live_of(&session.id, cx);
        if !board && (live.busy() || live.page().is_some()) {
            return Some(self.see_button(session, live.run.as_ref(), compact, cx));
        }
        let kind = kind?;
        let id = session.id.clone();
        let label = if compact { "" } else { kind.label };
        // A board's own button is Deploy.
        let button = if board {
            design::button("code-run", label, cx)
        } else {
            design::primary_button("code-run", label, cx)
        }
        .icon(IconName::Play);
        let plan = live.plan.filter(|_| !board);
        // A phone finds Run by the end of this name.
        let (name, hint) = match &plan {
            Some(RunPlan::Script(script)) => (
                format!("{} ({}) this project", kind.label, script.command),
                format!(
                    "Runs {} in a terminal of this session and shows the page here. Its script: {}",
                    script.command, script.script
                ),
            ),
            Some(RunPlan::Page) => (
                format!("{} this project", kind.label),
                "Shows this page here. Sovra opens its files itself, only on this computer."
                    .to_owned(),
            ),
            None => (
                format!("{} this project", kind.label),
                "The helper builds and starts the project and tells you how to see it".to_owned(),
            ),
        };
        let asks_helper = plan.is_none();
        Some(
            button
                .accessibility_label(name)
                .tooltip(hint)
                // Only the helper has to be free first.
                .disabled(self.pending.is_some() || (asks_helper && running))
                .on_click(cx.listener(move |view, _, _, cx| {
                    match plan.clone() {
                        // From a phone the helper does it, with its usual questions:
                        // nobody read the command there.
                        Some(plan) if !is_remote_input(cx) => view.start_live(&id, plan, cx),
                        _ => view.dispatch(
                            CodeCommand::Run {
                                session_id: id.clone(),
                            },
                            cx,
                        ),
                    }
                }))
                .into_any_element(),
        )
    }

    fn see_button(
        &self,
        session: &CodeSessionSummary,
        run: Option<&LiveRun>,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = session.id.clone();
        let shown = self.live_in_front(&id);
        let (name, whole) = run.map_or_else(|| (SEE.to_owned(), None), see_name);
        let address = run.and_then(LiveRun::address).cloned();
        let label = if compact { "" } else { SEE };
        let button = if shown {
            design::button("code-live-open", label, cx).ghost()
        } else {
            design::primary_button("code-live-open", label, cx)
        };
        button
            .icon(IconName::MonitorPlay)
            .accessibility_label(name)
            .tooltip(match whole {
                _ if shown => "Hide the page. The project keeps running.".to_owned(),
                Some(whole) => format!("Your project is running. Opens {whole} here."),
                None => "Your project is running. See its page here.".to_owned(),
            })
            .selected(shown)
            .toggled(shown)
            .on_click(cx.listener(move |view, _, _, cx| {
                if shown {
                    view.hide_live(&id, cx);
                } else {
                    view.open_named(&id, address.clone(), cx);
                }
            }))
            .into_any_element()
    }

    /// A line under the conversation while there is something to see and the pane is
    /// closed: it would cover what somebody reads, or they closed it, or its address
    /// is one to look at first.
    pub(super) fn live_note(
        &self,
        session: &CodeSessionSummary,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if session.device.is_some() || self.live.shown(&session.id) {
            return None;
        }
        let live = self.live_of(&session.id, cx);
        let run = live.run?;
        let (words, label, (name, whole)) = match &run.phase {
            LivePhase::Running { address } => (
                format!("Your project is running at {}.", address.shown()),
                SEE,
                see_name(&run),
            ),
            LivePhase::Failed(failure) => (
                format!("Your project didn't start. {}", failure.reason),
                "See what happened",
                ("See what happened".to_owned(), None),
            ),
            LivePhase::Starting { .. } | LivePhase::Stopped { .. } => return None,
        };
        let t = design::tokens(cx);
        let id = session.id.clone();
        let button = if matches!(run.phase, LivePhase::Running { .. }) {
            design::primary_button("code-live-see", label, cx).icon(IconName::MonitorPlay)
        } else {
            design::button("code-live-see", label, cx)
        };
        let button = match whole {
            Some(whole) => button.tooltip(format!("Opens {whole} here.")),
            None => button,
        };
        let address = run.address().cloned();
        Some(
            h_flex()
                .id("code-live-note")
                .test_support()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap(t.cockpit.inset)
                .p(t.cockpit.inset)
                // One family with the lines that say what happened: the quiet
                // ground, a radius of 10 and 13 words.
                .rounded(t.cockpit.line_radius)
                .bg(t.subtle)
                .child(
                    design::announced(div().id("code-live-note-text").test_support())
                        .role(Role::Status)
                        .aria_label(words.clone())
                        .flex_1()
                        .min_w(t.layout.filter_width)
                        .whitespace_normal()
                        .sovra_text(TextRole::Note, cx)
                        .child(words),
                )
                .child(button.accessibility_label(name).on_click(
                    cx.listener(move |view, _, _, cx| view.open_named(&id, address.clone(), cx)),
                ))
                .into_any_element(),
        )
    }

    /// The pane of `session`, when it is open; `None` for the session hides every page.
    /// Call it once in each frame. The caller places it: beside the conversation when
    /// [`design::WidthClass::fits_detail_pane`], alone when [`Self::live_fills`],
    /// otherwise instead of the conversation.
    pub(super) fn live_pane(
        &mut self,
        session: Option<&CodeSessionSummary>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let session = session.filter(|session| self.live_in_front(&session.id));
        self.live.drawn = session.map(|session| session.id.clone());
        let pane = session.map(|session| {
            let live = self.live_of(&session.id, cx);
            self.keep_page(&session.id, &live, cx);
            self.draw_live(session, &live, cx)
        });
        self.live.settle(cx);
        pane
    }

    /// Makes the page of a project that answers, and lets go of the oldest one when
    /// there are too many.
    fn keep_page(&mut self, session_id: &str, live: &LiveOutput, cx: &mut Context<Self>) {
        self.live.looks += 1;
        let looks = self.live.looks;
        let Some(pane) = self.live.panes.get_mut(session_id) else {
            return;
        };
        pane.looked = looks;
        let Some((run, address)) = live
            .run
            .as_ref()
            .and_then(|run| Some((run, run.address()?)))
        else {
            return;
        };
        let may_open = pane.may_open(run);
        if may_open && pane.page.as_ref().is_some_and(|(of, _)| *of == run.number) {
            return;
        }
        close(pane, cx);
        if !may_open {
            return;
        }
        let (address, width) = (address.clone(), pane.width);
        let page = cx.new(|cx| LivePage::new(address, width, cx));
        // The bar above it says how loading goes. Ends with the page.
        cx.observe(&page, |_, _, cx| cx.notify()).detach();
        pane.page = Some((run.number, page));
        while self
            .live
            .panes
            .values()
            .filter(|pane| pane.page.is_some())
            .count()
            > MAX_PAGES
        {
            let Some(oldest) = self
                .live
                .panes
                .values_mut()
                .filter(|pane| pane.page.is_some())
                .min_by_key(|pane| pane.looked)
            else {
                break;
            };
            oldest.agreed = None;
            close(oldest, cx);
        }
    }

    fn draw_live(
        &self,
        session: &CodeSessionSummary,
        live: &LiveOutput,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let pane = self.live.panes.get(&session.id);
        let waiting = pane.is_some_and(|pane| pane.pressed.is_some());
        let page = pane
            .and_then(|pane| pane.page.as_ref())
            .map(|(_, page)| page.clone())
            .filter(|_| live.page().is_some() && !waiting);
        let body = match (&live.run, &page) {
            (_, Some(page)) => page.clone().into_any_element(),
            _ if waiting => Self::starting("", false, live, cx),
            (Some(run), None) => match &run.phase {
                LivePhase::Starting { last_line, slow } => {
                    Self::starting(last_line, *slow, live, cx)
                }
                LivePhase::Running { address } => Self::named(session, address, cx),
                LivePhase::Stopped { why } => Self::stopped(session, *why, run, live, cx),
                LivePhase::Failed(failure) => Self::failed(session, failure, live, cx),
            },
            (None, None) => Self::not_started(session, live, cx),
        };
        v_flex()
            .id("live-pane")
            .test_support()
            .role(Role::Group)
            .aria_label("Your project, running")
            .relative()
            .size_full()
            .min_w_0()
            .min_h_0()
            // The page is drawn over everything, so it stops short of the edge that
            // sizes the terminal under it.
            .when(self.terminal_docked(cx), |pane| pane.pb(t.space.compact))
            .sovra_surface(Surface::Canvas, cx)
            .child(design::width_probe(cx, |view: &mut Self| {
                &mut view.live.width_class
            }))
            .child(self.live_toolbar(session, live, page.as_ref(), waiting, cx))
            .children(
                page.as_ref()
                    .and_then(|page| Self::outside_question(page, cx)),
            )
            .child(
                div()
                    .id("live-body")
                    .test_support()
                    .flex_1()
                    .w_full()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .p(t.space.hair)
                    .child(body),
            )
            .into_any_element()
    }

    /// Where the page is and what can be done with it, in one row where that fits.
    fn live_toolbar(
        &self,
        session: &CodeSessionSummary,
        live: &LiveOutput,
        page: Option<&Entity<LivePage>>,
        waiting: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let beside = self.width_class.fits_detail_pane();
        let full = self.live.full(&session.id);
        let class = self.live.width_class;
        // Words beside the icons only where they don't crowd the address.
        let short = class < design::WidthClass::Expanded;
        let (heading, status) = heading(live, page, waiting, cx);
        let id = || session.id.clone();
        let mut bar = h_flex()
            .id("live-toolbar")
            .test_support()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.compact)
            .p(t.space.compact);
        if !beside {
            let id = id();
            // A second row of buttons would leave the page no height there.
            let label = if self.tiny() { "" } else { "Show the chat" };
            bar = bar.child(
                design::button("live-back", label, cx)
                    .icon(IconName::ArrowLeft)
                    .accessibility_label("Show the chat")
                    .tooltip("Show the chat")
                    .on_click(cx.listener(move |view, _, _, cx| view.hide_live(&id, cx))),
            );
        }
        bar = bar.child(
            h_flex()
                .flex_1()
                .min_w(t.layout.compact_control_height)
                .items_center()
                .gap(t.space.small)
                .pl(t.space.small)
                .child(
                    div()
                        .id("live-heading")
                        .test_support()
                        .role(Role::Heading)
                        .aria_label(heading.clone())
                        .min_w_0()
                        .truncate()
                        .sovra_text(TextRole::SectionTitle, cx)
                        .child(heading),
                )
                .child(
                    design::announced(div().id("live-status").test_support())
                        .role(Role::Status)
                        .aria_label(status)
                        .flex_shrink_0()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(status),
                ),
        );
        if let Some(page) = page {
            let (again, out) = (page.clone(), page.clone());
            bar = bar
                .child(
                    design::bar_button("live-reload", "Reload", IconName::RefreshCw, short, cx)
                        .accessibility_label("Load the page again")
                        .on_click(move |_, _, cx| again.update(cx, LivePage::reload)),
                )
                .child(
                    design::bar_button(
                        "live-browser",
                        "Open in browser",
                        IconName::ExternalLink,
                        short,
                        cx,
                    )
                    .accessibility_label("Open this page in your own browser")
                    .on_click(move |_, _, cx| {
                        if !decline_phone_action("Open the page on the computer.", cx) {
                            let url = out.read(cx).url();
                            cx.open_url(&url);
                        }
                    }),
                )
                .children(self.width_choices(&session.id, short, cx));
        }
        if live.busy() && !waiting {
            let id = id();
            bar = bar.child(
                design::bar_button("live-stop", "Stop", IconName::Square, short, cx)
                    .accessibility_label("Stop the project")
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.dispatch(
                            CodeCommand::Live(LiveCommand::Stop {
                                session_id: id.clone(),
                            }),
                            cx,
                        );
                    })),
            );
        }
        if beside {
            let (whole, shut) = (id(), id());
            bar = bar
                .child(
                    design::bar_button(
                        "live-full",
                        if full { "Show the chat" } else { "Full size" },
                        if full {
                            IconName::Minimize2
                        } else {
                            IconName::Maximize2
                        },
                        short,
                        cx,
                    )
                    .accessibility_label(if full {
                        "Make the page smaller and show the chat beside it"
                    } else {
                        "Give the page all the room"
                    })
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if let Some(pane) = view.live.panes.get_mut(&whole) {
                            if pane.place == Place::Full {
                                pane.share();
                            } else {
                                pane.place = Place::Full;
                                view.front = Front::Chat;
                                view.files_open = None;
                                view.rail_open = None;
                                view.panels.strip = Strip::None;
                            }
                        }
                        cx.notify();
                    })),
                )
                .child(
                    design::bar_button("live-close", "Close", IconName::X, short, cx)
                        .accessibility_label("Close the page. The project keeps running.")
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if let Some(pane) = view.live.panes.get_mut(&shut) {
                                close(pane, cx);
                            }
                            view.hide_live(&shut, cx);
                        })),
                );
        }
        bar
    }

    /// The page as on a phone or a tablet, where the pane is wider than one.
    fn width_choices(
        &self,
        session_id: &str,
        short: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let class = self.live.width_class;
        let now = self
            .live
            .panes
            .get(session_id)
            .map_or(PageWidth::Full, |pane| pane.width);
        let mut choices = Vec::new();
        for (id, label, name, icon, width, from) in [
            (
                "live-phone",
                "Phone",
                "See the page as wide as on a phone",
                IconName::Smartphone,
                PageWidth::Phone,
                design::WidthClass::Medium,
            ),
            (
                "live-tablet",
                "Tablet",
                "See the page as wide as on a tablet",
                IconName::Tablet,
                PageWidth::Tablet,
                design::WidthClass::Expanded,
            ),
        ] {
            // A choice that was made stays there to be undone.
            if class < from && now != width {
                continue;
            }
            let session_id = session_id.to_owned();
            choices.push(
                design::bar_button(id, label, icon, short, cx)
                    .accessibility_label(name)
                    .selected(now == width)
                    .toggled(now == width)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if let Some(pane) = view.live.panes.get_mut(&session_id) {
                            pane.width = if pane.width == width {
                                PageWidth::Full
                            } else {
                                width
                            };
                            let width = pane.width;
                            if let Some((_, page)) = &pane.page {
                                page.update(cx, |page, cx| page.set_width(width, cx));
                            }
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        choices
    }

    /// The page asked for a place outside this computer. Sovra's own button answers,
    /// which the page cannot press.
    fn outside_question(
        page: &Entity<LivePage>,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let link = page.read(cx).outside()?.clone();
        let t = design::tokens(cx);
        let words = format!(
            "This page asked for {}, which is not part of your project.",
            link.site
        );
        let (open, leave) = (page.clone(), page.clone());
        Some(
            h_flex()
                .id("live-outside")
                .test_support()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .flex_wrap()
                .items_center()
                .gap(t.space.small)
                .px(t.space.medium)
                .py(t.space.compact)
                .bg(t.subtle)
                .child(
                    design::announced(div().id("live-outside-text").test_support())
                        .role(Role::Status)
                        .aria_label(words.clone())
                        .flex_1()
                        .min_w(t.layout.filter_width)
                        .whitespace_normal()
                        .sovra_text(TextRole::Caption, cx)
                        .child(words),
                )
                .child(
                    design::button("live-outside-open", "Open in my browser", cx)
                        .accessibility_label(format!("Open {} in my browser", link.url))
                        .tooltip(link.url)
                        .on_click(move |_, _, cx| {
                            if decline_phone_action("Open the link on the computer.", cx) {
                                return;
                            }
                            if let Some(link) = open.update(cx, LivePage::take_outside) {
                                cx.open_url(&link.url);
                            }
                        }),
                )
                .child(
                    design::button("live-outside-no", "Not now", cx)
                        .ghost()
                        .on_click(move |_, _, cx| {
                            leave.update(cx, LivePage::take_outside);
                        }),
                ),
        )
    }

    /// A message in the middle of the pane, which scrolls when the pane is small.
    fn live_message(content: impl IntoElement, cx: &App) -> AnyElement {
        let t = design::tokens(cx);
        div()
            .id("live-message")
            .test_support()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .p(t.space.large)
            .child(
                h_flex().w_full().min_w_0().justify_center().child(
                    v_flex()
                        .w_full()
                        .max_w(t.chat.column_width)
                        .min_w_0()
                        .gap(t.space.medium)
                        .child(content),
                ),
            )
            .into_any_element()
    }

    fn starting(last_line: &str, slow: bool, live: &LiveOutput, cx: &App) -> AnyElement {
        let t = design::tokens(cx);
        let installs = matches!(&live.plan, Some(RunPlan::Script(script)) if script.installs);
        let words = if slow {
            "Your project is running, but no page has opened yet. It may not have one. The terminal shows what it says."
        } else if installs {
            "Starting your project. It gets its parts first, which can take a few minutes."
        } else {
            "Starting your project. Its page opens here."
        };
        Self::live_message(
            v_flex()
                .w_full()
                .min_w_0()
                .gap(t.space.medium)
                .child(
                    h_flex()
                        .min_w_0()
                        .items_start()
                        .gap(t.space.small)
                        .child(design::status_icon(IconName::LoaderCircle, |icon| {
                            icon.size(t.layout.icon_medium).text_color(t.text_secondary)
                        }))
                        .child(
                            design::announced(div().id("live-starting").test_support())
                                .role(Role::Status)
                                .aria_label(words)
                                .flex_1()
                                .min_w_0()
                                .whitespace_normal()
                                .sovra_text(TextRole::Body, cx)
                                .child(words),
                        ),
                )
                .children(
                    (!last_line.is_empty())
                        .then(|| printed("live-last-line", vec![last_line.to_owned()], cx)),
                ),
            cx,
        )
    }

    fn stopped(
        session: &CodeSessionSummary,
        why: Stopped,
        run: &LiveRun,
        live: &LiveOutput,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let words = match (why, run.started_by) {
            (Stopped::ByPerson, _) => "Your project is stopped.",
            (Stopped::Finished, _) => {
                "Your project ran and ended by itself, without a problem. It has no page to show."
            }
            (Stopped::NoAnswer, StartedBy::Someone) => {
                "The page no longer answers. When it is started again, it shows here."
            }
            (Stopped::NoAnswer, StartedBy::Sovra) => "The page no longer answers.",
        };
        Self::ready(session, "live-stopped", words, run.console, live, cx)
    }

    /// Somebody else named this address, and it is more than a server's first page.
    fn named(
        session: &CodeSessionSummary,
        address: &PageAddress,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let words = "Something is running at this address. Open it if you know what it is.";
        let whole = address.shown_whole();
        let (id, address) = (session.id.clone(), address.clone());
        let content = v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .child(
                design::announced(div().id("live-named").test_support())
                    .role(Role::Status)
                    .aria_label(words)
                    .w_full()
                    .whitespace_normal()
                    .sovra_text(TextRole::Body, cx)
                    .child(words),
            )
            .child(printed("live-named-address", vec![whole.clone()], cx))
            .child(
                h_flex().min_w_0().flex_wrap().child(
                    design::primary_button("live-named-open", "Open this page", cx)
                        .accessibility_label(format!("Open this page: {whole}"))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.open_named(&id, Some(address.clone()), cx);
                        })),
                ),
            );
        Self::live_message(content, cx)
    }

    fn not_started(
        session: &CodeSessionSummary,
        live: &LiveOutput,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let words = if live.plan.is_some() {
            "See your project here while it runs."
        } else {
            "Ask the helper to start your project. When it opens a page, you can see it here."
        };
        Self::ready(session, "live-idle", words, None, live, cx)
    }

    /// Nothing runs: what Start would run can be read before it is pressed.
    fn ready(
        session: &CodeSessionSummary,
        id: &'static str,
        words: &'static str,
        console: Option<u32>,
        live: &LiveOutput,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let content = v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .child(
                design::announced(div().id(id).test_support())
                    .role(Role::Status)
                    .aria_label(words)
                    .w_full()
                    .whitespace_normal()
                    .sovra_text(TextRole::Body, cx)
                    .child(words),
            )
            .children(live.plan.as_ref().map(|plan| what_starts(plan, cx)))
            .child(
                h_flex()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.small)
                    .children(Self::start_button(session, "Start", live, true, cx))
                    .children(Self::terminal_button(session, console, cx)),
            );
        Self::live_message(content, cx)
    }

    fn failed(
        session: &CodeSessionSummary,
        failure: &Failure,
        live: &LiveOutput,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let run = live.run.as_ref();
        let request = run.and_then(LiveRun::request_to_fix);
        let id = session.id.clone();
        let content = v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .child(
                h_flex()
                    .min_w_0()
                    .items_start()
                    .gap(t.space.small)
                    .child(
                        Icon::new(IconName::TriangleAlert)
                            .size(t.layout.icon_medium)
                            .text_color(cx.theme().danger),
                    )
                    .child(
                        div()
                            .id("live-failed")
                            .test_support()
                            .role(Role::Alert)
                            .aria_label(format!("Your project didn't start. {}", failure.reason))
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .sovra_text(TextRole::Body, cx)
                            .child(format!("Your project didn't start. {}", failure.reason)),
                    ),
            )
            .child(
                h_flex()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.small)
                    .children(request.map(|request| {
                        design::primary_button("live-ask", "Ask the helper to fix it", cx)
                            .accessibility_label("Ask the helper to fix it")
                            .tooltip("Puts what happened in the message box. You press Send.")
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.ask_to_fix(&id, &request, window, cx);
                            }))
                    }))
                    .children(Self::start_button(session, "Try again", live, false, cx))
                    .children(Self::terminal_button(
                        session,
                        run.and_then(|run| run.console),
                        cx,
                    )),
            )
            .children((!failure.lines.is_empty()).then(|| {
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.compact)
                    .child(
                        div()
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(t.text_secondary)
                            .child("The last lines it printed"),
                    )
                    .child(printed("live-lines", failure.lines.clone(), cx))
            }));
        Self::live_message(content, cx)
    }

    fn start_button(
        session: &CodeSessionSummary,
        label: &'static str,
        live: &LiveOutput,
        primary: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let plan = live.plan.clone()?;
        let name = plan.command().map_or_else(
            || format!("{label}: show this project's page"),
            |command| format!("{label}: {command}"),
        );
        let id = session.id.clone();
        let button = if primary {
            design::primary_button("live-start", label, cx)
        } else {
            design::button("live-start", label, cx)
        };
        Some(
            button
                .icon(IconName::Play)
                .accessibility_label(name)
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.start_live(&id, plan.clone(), cx);
                }))
                .into_any_element(),
        )
    }

    fn terminal_button(
        session: &CodeSessionSummary,
        console: Option<u32>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let console = console?;
        let id = session.id.clone();
        Some(
            design::button("live-terminal", "Show the terminal", cx)
                .icon(IconName::SquareTerminal)
                .accessibility_label("Show the terminal")
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.step_aside(&id, cx);
                    view.open_console_number(&id, console, window, cx);
                }))
                .into_any_element(),
        )
    }

    /// The next step is in the conversation, so it must be in view.
    fn step_aside(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if self.width_class.fits_detail_pane() {
            if let Some(pane) = self.live.panes.get_mut(session_id) {
                pane.share();
            }
        } else {
            self.hide_live(session_id, cx);
        }
        cx.notify();
    }

    /// Puts what went wrong under anything already typed. The person presses Send.
    fn ask_to_fix(
        &mut self,
        session_id: &str,
        request: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step_aside(session_id, cx);
        // On a small page the terminal would leave the box little room.
        if self.cut_short(cx) {
            self.hide_terminal(cx);
        }
        let Some(draft) = self.drafts.get(session_id) else {
            return;
        };
        draft.input.clone().update(cx, |input, cx| {
            let typed = input.value().trim_end().to_owned();
            let text = if typed.is_empty() {
                request.to_owned()
            } else {
                format!("{typed}\n\n{request}")
            };
            // Not `set_value`: this one is kept as a draft and can be undone.
            input.replace_all(text, window, cx);
            input.focus_handle(cx).focus(window, cx);
        });
        cx.notify();
    }
}

const SEE: &str = "See it running";

/// The name of the button that opens the page of `run`, and the whole address when the
/// person's press is what allows it.
fn see_name(run: &LiveRun) -> (String, Option<String>) {
    let whole = run
        .address()
        .filter(|_| !run.opens_by_itself())
        .map(PageAddress::shown_whole);
    let name = whole
        .as_ref()
        .map_or_else(|| SEE.to_owned(), |whole| format!("{SEE}: {whole}"));
    (name, whole)
}

/// Where the page is, or what is starting, with one word on how it goes.
fn heading(
    live: &LiveOutput,
    page: Option<&Entity<LivePage>>,
    waiting: bool,
    cx: &App,
) -> (String, &'static str) {
    if let Some(page) = page {
        let page = page.read(cx);
        return (page.heading(), page.status());
    }
    let status = match live.run.as_ref().map(|run| &run.phase) {
        _ if waiting => "Starting…",
        Some(LivePhase::Running { address }) => return (address.shown(), ""),
        Some(LivePhase::Starting { .. }) => "Starting…",
        Some(LivePhase::Stopped { .. }) => "Stopped",
        Some(LivePhase::Failed(_)) => "Didn't start",
        None => "",
    };
    ("Your project".to_owned(), status)
}

/// What a program printed, as it printed it.
fn printed(id: &'static str, lines: Vec<String>, cx: &App) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    div()
        .id(id)
        .test_support()
        .role(Role::Group)
        .aria_label(lines.join("\n"))
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .p(t.space.medium)
        .sovra_surface(Surface::Matte, cx)
        .sovra_text(TextRole::Caption, cx)
        .font_family(cx.theme().mono_font_family.clone())
        .children(
            lines
                .into_iter()
                .map(|line| div().w_full().min_w_0().whitespace_normal().child(line)),
        )
}

/// What Start runs, word for word.
fn what_starts(plan: &RunPlan, cx: &App) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let (words, command) = match plan {
        RunPlan::Script(script) => (
            format!(
                "Start runs this command in a terminal of this session. It runs with your own access to this computer, like a command you type yourself. Its script: {}",
                script.script
            ),
            Some(script.command.clone()),
        ),
        RunPlan::Page => (
            "Start shows index.html. Sovra opens the project's files itself, only on this computer."
                .to_owned(),
            None,
        ),
    };
    v_flex()
        .id("live-plan")
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .children(command.map(|command| printed("live-command", vec![command], cx)))
        .child(
            div()
                .w_full()
                .whitespace_normal()
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child(words),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Shell;
    use crate::remote_control_view::set_remote_input;
    use gpui_kit::component::Root;
    use gpui_kit::{TestAppContext, px, size};
    use sovra_runtime::Client;

    fn answering() -> LiveOutput {
        LiveOutput {
            plan: None,
            run: Some(LiveRun {
                number: 1,
                started_by: StartedBy::Someone,
                command: None,
                console: None,
                phase: LivePhase::Running {
                    address: PageAddress::parse("http://localhost:5173/").expect("an address"),
                },
            }),
        }
    }

    /// Work a phone asked for, or allowed, opens nothing on the computer. The next
    /// message typed at the computer makes it the computer's again.
    #[gpui_kit::test]
    fn a_phone_never_opens_the_pane(cx: &mut TestAppContext) {
        let (client, _commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut held = None;
        cx.open_window(size(px(1600.), px(900.)), |window, cx| {
            let shell = cx.new(|cx| Shell::new(0, window, cx));
            held = Some(shell.read(cx).code_view.clone());
            Root::new(shell, window, cx)
        });
        let code = held.expect("the window holds Code");
        let state = CodeState {
            active: Some("t".into()),
            ..CodeState::default()
        };
        for (phone, last_typed_here, opens) in [
            (None, false, true),
            (Some(true), false, false),
            (Some(false), false, false),
            (Some(true), true, true),
        ] {
            code.update(cx, |view, cx| {
                view.live = LivePanes::default();
                view.page = Page::Session;
                view.width_class = design::WidthClass::Large;
                match phone {
                    Some(true) => {
                        set_remote_input(true, cx);
                        view.live_asked(false, cx);
                        set_remote_input(false, cx);
                    }
                    // Its own list of sessions goes past this window.
                    Some(false) => view.live_asked_by_phone(),
                    None => {}
                }
                // What the page asks for on its own is nobody's.
                view.live_asked(false, cx);
                if last_typed_here {
                    view.live_asked(true, cx);
                }
                view.live_changed("t", &answering(), &state, cx);
                assert_eq!(view.live.shown("t"), opens, "{phone:?} {last_typed_here}");
            });
        }
    }
}
