//! Knowledge: one calm page that finds things and shows a little of everything
//! Sovra knows, and a page of its own for each part of it.
//!
//! One place shows at a time. Every line and every **See all** on the home page
//! leads to a place, and one button leads back.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, button::ButtonVariants as _, h_flex, input::Input, v_flex,
};
use gpui_kit::{
    App, Context, FocusHandle, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    Point, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div,
    prelude::FluentBuilder as _,
};
use sovra_core::connections::{ChannelKind, ConnectionCommand};
use sovra_core::people::Reach;
use sovra_core::{
    BeliefPicture, BeliefStanding, Command, MemoryExplanation, MemoryReviewState, StoryStep,
    memory_explanation,
};

use crate::RuntimeClient;
use crate::design::{self, SovraStyled as _, Surface, TextRole};
use crate::shell::Shell;

mod about_you;
mod discoveries;
mod guide;
mod home;
pub(crate) mod parts;
mod patterns;
mod people;
mod top;
mod vocabulary;

pub(crate) use patterns::PatternPlace;
pub(crate) use people::PeopleListCache;

/// What Knowledge is showing. Each is a page of its own; only one shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum KnowledgePlace {
    /// Search, and a few lines of everything.
    #[default]
    Home,
    /// What a person is asked to decide.
    Waiting,
    AboutYou,
    Folders,
    People,
    /// How things connect, and what kind everything is.
    Map,
    /// What has already happened in chats, and what may come of it.
    Happened,
    /// How remembering works.
    Guide,
}

impl KnowledgePlace {
    fn title(self) -> &'static str {
        match self {
            Self::Home => "Knowledge",
            Self::Waiting => "Waiting for you",
            Self::AboutYou => "About you",
            Self::Folders => "Folders",
            Self::People => "People",
            Self::Map => "Map",
            Self::Happened => "What has happened",
            Self::Guide => "How remembering works",
        }
    }
}

/// Where a person is on Knowledge, and what the home page shows of itself.
pub(crate) struct KnowledgePage {
    place: KnowledgePlace,
    /// How far down the home page was when a place was opened from it.
    home_at: Point<Pixels>,
    /// The newest saved details, asked for apart from the list on **About you**:
    /// a search or an older page there must not change the home page.
    newest: MemoryReviewState,
    menu: Option<top::Menu>,
    add_focus: FocusHandle,
    more_focus: FocusHandle,
    /// Room across and down in points, of the search box and of the page.
    bar: Option<(u16, u16)>,
    page: Option<(u16, u16)>,
}

impl KnowledgePage {
    pub(crate) fn new(cx: &App) -> Self {
        Self {
            place: KnowledgePlace::Home,
            home_at: Point::default(),
            newest: MemoryReviewState::counting_from(NEWEST_REQUESTS),
            menu: None,
            add_focus: cx.focus_handle(),
            more_focus: cx.focus_handle(),
            bar: None,
            page: None,
        }
    }

    pub(crate) fn shows(&self, place: KnowledgePlace) -> bool {
        self.place == place
    }
}

/// The home page asks for saved details under numbers of its own, far from the
/// ones **About you** counts up from, so neither takes the other's answer.
const NEWEST_REQUESTS: u64 = 1 << 62;

impl Shell {
    /// The page starts at its top again, if `place` is the one that shows.
    pub(crate) fn back_to_top_of(&self, place: KnowledgePlace) {
        if self.knowledge.shows(place) {
            self.knowledge_scroll.set_offset(Point::default());
        }
    }

    /// Shows one place of Knowledge, and what it needs is asked for.
    pub(crate) fn open_knowledge(&mut self, place: KnowledgePlace, cx: &mut Context<Self>) {
        self.knowledge_map.close();
        let before = std::mem::replace(&mut self.knowledge.place, place);
        self.knowledge.menu = None;
        if before == KnowledgePlace::Home && place != before {
            self.knowledge.home_at = self.knowledge_scroll.offset();
        }
        match place {
            KnowledgePlace::Home => {
                self.explorer.reading_personal_source = false;
                self.load_newest_details(cx);
            }
            KnowledgePlace::AboutYou => self
                .memory_view
                .update(cx, crate::memory_view::MemoryView::arrive),
            KnowledgePlace::Map => self.load_saved_relationships(cx),
            // The list first. Who opens somebody in it says so afterwards.
            KnowledgePlace::People => self.people_selected = None,
            KnowledgePlace::Waiting
            | KnowledgePlace::Folders
            | KnowledgePlace::Happened
            | KnowledgePlace::Guide => {}
        }
        // Home goes on where it was left. A place starts at its beginning.
        self.knowledge_scroll
            .set_offset(if place == KnowledgePlace::Home && before != place {
                self.knowledge.home_at
            } else {
                Point::default()
            });
        cx.notify();
    }

    /// Knowledge was chosen in the sidebar while it was already open.
    pub(crate) fn knowledge_pressed_again(&mut self, cx: &mut Context<Self>) {
        self.open_knowledge(KnowledgePlace::Home, cx);
        self.knowledge_scroll.set_offset(Point::default());
    }

    /// Knowledge has come on screen: what it shows is asked for again.
    pub(crate) fn knowledge_arrives(&mut self, cx: &mut Context<Self>) {
        match self.knowledge.place {
            KnowledgePlace::Home => self.load_newest_details(cx),
            KnowledgePlace::AboutYou => self
                .memory_view
                .update(cx, crate::memory_view::MemoryView::arrive),
            KnowledgePlace::Map => self.load_saved_relationships(cx),
            KnowledgePlace::Waiting
            | KnowledgePlace::Folders
            | KnowledgePlace::People
            | KnowledgePlace::Happened
            | KnowledgePlace::Guide => {}
        }
    }

    /// Opens Knowledge on the people list. Tests use this when the sidebar rail covers the tab.
    pub fn open_knowledge_people(&mut self, cx: &mut Context<Self>) {
        self.select_tab(sovra_core::NavTab::Knowledge, cx);
        self.open_knowledge(KnowledgePlace::People, cx);
    }
}

pub(crate) fn render_knowledge_view(
    shell: &Shell,
    compact: bool,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    if shell.knowledge_map.open {
        return crate::knowledge_map::render(shell, cx).into_any_element();
    }
    if shell.knowledge.place == KnowledgePlace::AboutYou
        && shell.memory_view.read(cx).source_only()
        && !shell.explorer.reading_personal_source
    {
        return about_you::source_from_chat(shell, cx).into_any_element();
    }
    let place = shell.knowledge.place;
    let home = place == KnowledgePlace::Home;
    let floats = if home { top::floats(shell, cx) } else { None };
    let width = wide(shell, cx);
    let search = home.then(|| top::search_bar(shell, cx));
    let (afloat, along) = match floats {
        Some(_) => (search.map(|bar| top::afloat(bar, width, cx)), None),
        None => (None, search),
    };
    let inside = match place {
        KnowledgePlace::Home => home::render(shell, cx).into_any_element(),
        KnowledgePlace::Waiting => home::waiting_page(shell, cx).into_any_element(),
        KnowledgePlace::AboutYou => about_you::render(shell, cx).into_any_element(),
        KnowledgePlace::Folders => crate::file_index_view::render(shell, cx).into_any_element(),
        KnowledgePlace::People => people::render(shell, cx).into_any_element(),
        KnowledgePlace::Map => discoveries::place(shell, cx).into_any_element(),
        KnowledgePlace::Happened => patterns::render(shell, cx).into_any_element(),
        KnowledgePlace::Guide => guide::render(shell, cx).into_any_element(),
    };
    let page = v_flex()
        .id("sovra-knowledge-view")
        .role(gpui_kit::Role::ScrollView)
        .aria_label("Knowledge")
        .test_support()
        .size_full()
        .min_w_0()
        .min_h_0()
        .overflow_y_scroll()
        .track_scroll(&shell.knowledge_scroll)
        .px(t.space.medium)
        .pb(t.space.large)
        .child(
            v_flex()
                .id("knowledge-column")
                .test_support()
                .relative()
                .w_full()
                .max_w(width)
                .mx_auto()
                .min_w_0()
                .flex_shrink_0()
                .gap(t.space.large)
                .when_some(floats, |page, high| page.pt(high))
                .children(along)
                .child(inside)
                .children(floats.map(design::library::clear_of_bar)),
        );
    v_flex()
        .id("knowledge-page")
        .test_support()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .h_full()
        .child(top::render(shell, width, compact, cx))
        .child(
            div()
                .relative()
                .flex_1()
                .w_full()
                .min_w_0()
                .min_h_0()
                .child(top::page_probe(cx))
                .child(design::follows_keyboard(&shell.knowledge_scroll, page))
                // What runs on past the search box fades out over it.
                .children(floats.map(|_| {
                    design::scroll_edge(design::ScrollEnd::Top, &shell.knowledge_scroll, cx)
                }))
                .children(afloat),
        )
        .into_any_element()
}

/// Lists and prose are read in one column. What shows a list beside what is
/// open in it, or a table, takes the width of a page.
fn wide(shell: &Shell, cx: &App) -> gpui_kit::Rems {
    let t = design::tokens(cx);
    match shell.knowledge.place {
        KnowledgePlace::Home if crate::knowledge_explorer::searching(shell, cx) => {
            t.layout.page_width
        }
        KnowledgePlace::Home
        | KnowledgePlace::Waiting
        | KnowledgePlace::Happened
        | KnowledgePlace::Guide => t.layout.reading_width,
        KnowledgePlace::AboutYou
        | KnowledgePlace::Folders
        | KnowledgePlace::People
        | KnowledgePlace::Map => t.layout.page_width,
    }
}
