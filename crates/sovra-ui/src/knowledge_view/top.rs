//! What stands over every place of Knowledge: its name, the way back, the two
//! menus of the home page, and the search box that floats over what it finds.

use super::*;
use crate::projects_view::parts::floating;
use gpui_kit::component::button::Button;
use gpui_kit::component::popover::Popover;
use gpui_kit::{AnyElement, Div, FontWeight, Rems, Role};

/// A menu open under its button. Only one of them is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Menu {
    Add,
    More,
}

/// The search box floats while it and the space around it take at most one part
/// in so many of the page's height.
const PARTS: f32 = 4.;

/// How much of the page the search box takes while it floats. In a low window
/// or with large text it would hide too much, and scrolls away with the page.
pub(super) fn floats(shell: &Shell, cx: &App) -> Option<Rems> {
    let margin = design::tokens(cx).space.medium;
    let ((_, bar), (_, page)) = (shell.knowledge.bar?, shell.knowledge.page?);
    let high = design::from_points(bar) + margin + margin;
    (high.0 * PARTS <= design::from_points(page).0).then_some(high)
}

/// Notes how much room the page has. A child of the page's own ground.
pub(super) fn page_probe(cx: &Context<Shell>) -> impl IntoElement + use<> {
    design::room_points_probe(cx, |shell: &mut Shell| &mut shell.knowledge.page)
}

pub(super) fn search_bar(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    div()
        .id("knowledge-search-bar")
        .test_support()
        .relative()
        .w_full()
        .min_w_0()
        .p(t.space.compact)
        .sovra_surface(Surface::Glass, cx)
        .rounded(t.radius.panel)
        // The wheel still moves the page. A press stays on the box.
        .block_mouse_except_scroll()
        .child(crate::knowledge_explorer::search_box(shell, cx))
        .child(design::room_points_probe(cx, |shell: &mut Shell| {
            &mut shell.knowledge.bar
        }))
        .into_any_element()
}

/// Puts `bar` over the page, as wide as what runs on under it.
pub(super) fn afloat(bar: AnyElement, cx: &Context<Shell>) -> Div {
    let t = design::tokens(cx);
    div().absolute().top_0().left_0().right_0().child(
        div().w_full().p(t.space.medium).child(
            div()
                .w_full()
                .max_w(t.layout.reading_width)
                .mx_auto()
                .child(bar),
        ),
    )
}

/// The name of the place and what stands beside it.
pub(super) fn render(
    shell: &Shell,
    width: Rems,
    compact: bool,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let place = shell.knowledge.place;
    let home = place == KnowledgePlace::Home;
    let back = (!home).then(|| back(shell, cx));
    let beside = home.then(|| {
        h_flex()
            .flex_shrink_0()
            .items_center()
            .gap(t.space.small)
            .child(add(shell, cx))
            .child(more(shell, cx))
    });
    div()
        .w_full()
        .flex_shrink_0()
        .px(t.space.medium)
        .pt(if compact { t.space.small } else { t.space.medium })
        .pb(t.space.small)
        .child(
            v_flex()
                .w_full()
                .max_w(width)
                .mx_auto()
                .min_w_0()
                .gap(t.space.hair)
                .children(back)
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .justify_between()
                        .items_center()
                        .gap(t.space.small)
                        .child(
                            div()
                                .id("knowledge-title")
                                .test_support()
                                .role(Role::Heading)
                                .aria_label(place.title())
                                .min_w_0()
                                .truncate()
                                .sovra_text(TextRole::PageTitle, cx)
                                .child(place.title()),
                        )
                        .children(beside),
                ),
        )
}

/// The one way back from a place. What was searched for is still there.
fn back(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let words = if crate::knowledge_explorer::searching(shell, cx) {
        "Back to search results"
    } else {
        "Back to Knowledge"
    };
    h_flex().child(
        design::text_button("knowledge-overview", words, cx)
            .icon(IconName::ChevronLeft)
            .on_click(cx.listener(|shell, _, _, cx| {
                shell.open_knowledge(KnowledgePlace::Home, cx);
            })),
    )
}

/// The one thing that puts more into Knowledge.
fn add(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let button = design::calm_button("knowledge-add", "Add", cx)
        .icon(IconName::Plus)
        .track_focus(&shell.knowledge.add_focus)
        // A screen reader says whether what it opens is showing.
        .toggled(shell.knowledge.menu == Some(Menu::Add))
        .tooltip("Add a folder, or tell Sovra something");
    opens(shell, Menu::Add, button, cx)
}

fn more(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let button = design::quiet_icon_button(
        "knowledge-more",
        IconName::Ellipsis,
        "More in Knowledge",
        cx,
    )
    .track_focus(&shell.knowledge.more_focus)
    .toggled(shell.knowledge.menu == Some(Menu::More));
    opens(shell, Menu::More, button, cx)
}

/// `button` with its menu under it.
fn opens(shell: &Shell, menu: Menu, button: Button, cx: &mut Context<Shell>) -> AnyElement {
    let view = cx.entity().downgrade();
    let focus = match menu {
        Menu::Add => shell.knowledge.add_focus.clone(),
        Menu::More => shell.knowledge.more_focus.clone(),
    };
    Popover::new(match menu {
        Menu::Add => "knowledge-add-menu",
        Menu::More => "knowledge-more-menu",
    })
    .anchor(gpui_kit::Anchor::TopRight)
    .open(shell.knowledge.menu == Some(menu))
    .on_open_change(cx.listener(move |shell, open: &bool, window, cx| {
        if *open {
            shell.knowledge.menu = Some(menu);
        } else if shell.knowledge.menu == Some(menu) {
            shell.knowledge.menu = None;
            focus.focus(window, cx);
        }
        cx.notify();
    }))
    .trigger(button)
    .content(move |_, _, cx| {
        let sheet = view
            .update(cx, |shell, cx| sheet(shell, menu, cx))
            .unwrap_or_else(|_| div().into_any_element());
        floating("knowledge-menu-popup", sheet)
    })
    .into_any_element()
}

/// What a menu's lines stand in. A long one scrolls.
fn sheet(shell: &Shell, menu: Menu, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let bars = Rems(t.layout.popover_reserve.0 + t.layout.control_height.0);
    let sheet = v_flex()
        .id("knowledge-menu")
        .test_support()
        .role(Role::Group)
        .aria_label(match menu {
            Menu::Add => "Add to Knowledge",
            Menu::More => "More in Knowledge",
        })
        .w(t.layout.composer_menu_width)
        .max_h(design::fit_within(
            shell.window_rems.1,
            bars,
            t.layout.notification_panel_max_height,
        ))
        .min_h_0()
        .overflow_y_scroll()
        .gap(t.space.hair);
    match menu {
        Menu::Add => sheet
            .child(design::in_sight(
                item(
                    "knowledge-add-folders",
                    IconName::FolderOpen,
                    "A folder",
                    cx,
                )
                .on_click(cx.listener(|shell, _, window, cx| {
                    shell.open_knowledge(KnowledgePlace::Folders, cx);
                    shell.choose_index_folder(window, cx);
                })),
            ))
            .child(design::in_sight(
                item(
                    "knowledge-add-detail",
                    IconName::Pencil,
                    "Something about you",
                    cx,
                )
                .on_click(cx.listener(|shell, _, window, cx| {
                    shell.tell_sovra_something(window, cx);
                })),
            )),
        Menu::More => sheet
            .child(design::in_sight(
                item(
                    "knowledge-menu-map",
                    IconName::Workflow,
                    "See the whole map",
                    cx,
                )
                .on_click(cx.listener(|shell, _, _, cx| {
                    shell.knowledge.menu = None;
                    shell.open_knowledge_map(cx);
                })),
            ))
            .child(design::in_sight(
                item(
                    "knowledge-happened",
                    IconName::Clock,
                    KnowledgePlace::Happened.title(),
                    cx,
                )
                .on_click(cx.listener(|shell, _, _, cx| {
                    shell.open_knowledge(KnowledgePlace::Happened, cx);
                })),
            ))
            .child(design::in_sight(
                item(
                    "knowledge-help",
                    IconName::BookOpen,
                    KnowledgePlace::Guide.title(),
                    cx,
                )
                .on_click(cx.listener(|shell, _, _, cx| {
                    shell.open_knowledge(KnowledgePlace::Guide, cx);
                })),
            )),
    }
    .into_any_element()
}

/// One press in a menu.
fn item(id: &'static str, icon: IconName, words: &'static str, cx: &Context<Shell>) -> Button {
    let t = design::tokens(cx);
    design::menu_row(id, Some(icon), words, cx)
        .px(t.space.small)
        .min_h(t.layout.compact_control_height)
        .font_weight(FontWeight::NORMAL)
}

impl Shell {
    /// Opens **About you** with the box for a detail in a person's own words.
    pub(crate) fn tell_sovra_something(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_knowledge(KnowledgePlace::AboutYou, cx);
        self.memory_view
            .update(cx, |view, cx| view.begin_note(window, cx));
    }
}
