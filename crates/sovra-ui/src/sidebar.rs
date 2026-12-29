//! Unified left sidebar: Brand header + collapse toggle, prominent `+ New Chat` hero CTA,
//! chunked & plain-language primary navigation (`Workspace` vs `Your AI & Setup`) with live
//! context badges and helpful tooltips, integrated conversation history, and user footer.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::InputState,
    v_flex,
};
use gpui_kit::{
    AnyElement, App, Context, ElementId, Entity, FocusHandle, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, ScrollHandle, StatefulInteractiveElement as _,
    StyleRefinement, Styled as _, TestSupportExt as _, WeakEntity, Window, div,
    prelude::FluentBuilder as _,
};
use sovra_core::models::ChromeKey;
use sovra_core::{NavTab, WorkspaceState};

use crate::chat_history_view::render_chat_history_section;
use crate::design::{self, SovraStyled as _, Surface, TextRole};
use crate::shell::{Shell, logo};

const PRIMARY_TABS: [NavTab; 10] = [
    NavTab::Chat,
    NavTab::Projects,
    NavTab::Code,
    NavTab::Skills,
    NavTab::Plugins,
    NavTab::Team,
    NavTab::Artifacts,
    NavTab::Schedules,
    NavTab::Workflows,
    NavTab::Groups,
];

const AI_SETUP_TABS: [NavTab; 5] = [
    NavTab::Models,
    NavTab::Training,
    NavTab::Knowledge,
    NavTab::Connections,
    NavTab::Settings,
];

/// Keeps the page a person has tabbed to in view. The list of pages is longer
/// than its room in a small window or at a large text size, and the keyboard can
/// land on an entry below the fold; the list then scrolls just enough to show it.
///
/// One of these belongs to each sidebar that can be on screen: the docked one
/// (the full list or the icon rail) and the drawer that opens over the rail.
pub(crate) struct NavKeyboard {
    /// The list the entries scroll in.
    scroll: ScrollHandle,
    /// One handle per page, by its `NavTab` number, so the shell can tell which
    /// entry holds the keyboard.
    focus: [FocusHandle; NavTab::ALL.len()],
    /// How the sidebar was last drawn, which says where each entry is in the list.
    chrome: std::cell::Cell<SidebarChrome>,
    /// The entry that held the keyboard in the last frame.
    last: Option<NavTab>,
    /// The page that was open, and how the sidebar was drawn then.
    open: Option<(NavTab, SidebarChrome)>,
}

impl NavKeyboard {
    pub(crate) fn new(cx: &mut App) -> Self {
        Self {
            scroll: ScrollHandle::new(),
            focus: std::array::from_fn(|_| cx.focus_handle()),
            chrome: std::cell::Cell::new(SidebarChrome::Docked),
            last: None,
            open: None,
        }
    }

    fn focus(&self, tab: NavTab) -> &FocusHandle {
        &self.focus[tab as usize]
    }

    /// Where `tab`'s row is among the children of the scrolling list.
    fn row(&self, tab: NavTab) -> Option<usize> {
        let place = |tabs: &[NavTab]| tabs.iter().position(|each| *each == tab);
        // The full list: the main pages, the group's heading, then the setup pages.
        let listed = || {
            place(&PRIMARY_TABS).or_else(|| Some(PRIMARY_TABS.len() + 1 + place(&AI_SETUP_TABS)?))
        };
        match self.chrome.get() {
            // After the expand and new-chat buttons.
            SidebarChrome::Collapsed => Some(RAIL_LEAD + place(&NavTab::ALL)?),
            SidebarChrome::Docked => listed(),
            // After the brand row and the new-chat button.
            SidebarChrome::Short => Some(SHORT_LEAD + listed()?),
        }
    }

    /// Called by the shell before each frame: when the keyboard has moved to
    /// another entry, or another page was opened, the list scrolls the least it
    /// can to show that entry.
    pub(crate) fn follow(&mut self, open: NavTab, window: &Window) {
        let open = (open, self.chrome.get());
        if self.open.replace(open) != Some(open)
            && let Some(row) = self.row(open.0)
        {
            self.scroll.scroll_to_item(row);
        }
        let now = NavTab::ALL
            .into_iter()
            .find(|tab| self.focus(*tab).is_focused(window));
        if now == self.last {
            return;
        }
        self.last = now;
        if let Some(row) = now.and_then(|tab| self.row(tab)) {
            self.scroll.scroll_to_item(row);
        }
    }
}

/// Children of the rail's list before its first page: expand and new chat.
const RAIL_LEAD: usize = 2;
/// Children of the short sidebar's list before its first page: brand and new chat.
const SHORT_LEAD: usize = 2;

/// The docked sidebar, rendered by its own entity so `Shell` can embed it with
/// [`Entity::cached`]: GPUI then reuses its last layout and paint until it is
/// notified. The window is redrawn for every batch of streamed words, every
/// cursor blink and every animation frame, and none of those change this
/// column; rebuilding every conversation row for each cost more than the
/// drawing. It is notified whenever the shell or the Models page says it
/// changed (`Shell::new`).
pub(crate) struct Sidebar {
    shell: WeakEntity<Shell>,
    short: bool,
    /// How often this view was built; tests check that streaming adds none.
    #[cfg(test)]
    pub(crate) renders: usize,
}

impl Sidebar {
    pub(crate) fn new(shell: WeakEntity<Shell>) -> Self {
        Self {
            shell,
            short: false,
            #[cfg(test)]
            renders: 0,
        }
    }

    /// The box the cached view fills, known without building it: the full
    /// column, or the narrow rail when it is collapsed.
    pub(crate) fn area(collapsed: bool, cx: &App) -> StyleRefinement {
        let t = design::tokens(cx);
        let mut area = StyleRefinement::default()
            .w(if collapsed {
                t.layout.history_compact_width
            } else {
                t.layout.sidebar_width
            })
            .h_full()
            .min_h_0();
        area.flex_shrink = Some(0.);
        area
    }
}

impl Render for Sidebar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        {
            self.renders += 1;
        }
        let Some(shell) = self.shell.upgrade() else {
            return div().into_any_element();
        };
        div()
            .relative()
            .size_full()
            .child(design::sidebar_height_probe(cx, |sidebar| {
                &mut sidebar.short
            }))
            .child(shell.update(cx, |shell, cx| shell.render_docked_sidebar(self.short, cx)))
            .into_any_element()
    }
}

/// How the sidebar fits the window. A short window cannot keep the page list
/// and the history floor on screen together, so those share one scroller.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SidebarChrome {
    Collapsed,
    Short,
    Docked,
}

impl SidebarChrome {
    pub(crate) fn from_flags(collapsed: bool, short_window: bool) -> Self {
        if collapsed {
            Self::Collapsed
        } else if short_window {
            Self::Short
        } else {
            Self::Docked
        }
    }
}

/// The two text boxes in the sidebar's list of conversations.
pub(crate) struct HistoryInputs<'a> {
    pub(crate) search: &'a Entity<InputState>,
    pub(crate) rename: &'a Entity<InputState>,
}

pub(crate) fn render_sidebar(
    state: &WorkspaceState,
    skills: &sovra_core::skills::SkillCatalog,
    connections_summary: Option<&str>,
    history: &HistoryInputs<'_>,
    chrome: SidebarChrome,
    keys: &NavKeyboard,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    keys.chrome.set(chrome);
    if matches!(chrome, SidebarChrome::Collapsed) {
        return render_collapsed_sidebar(state, keys, cx).into_any_element();
    }
    let t = design::tokens(cx);
    let border = cx.theme().border;
    let mut sidebar = v_flex()
        .id("sovra-sidebar")
        .test_support()
        .w(t.layout.sidebar_width)
        .h_full()
        .min_h_0()
        .flex_shrink_0()
        .justify_between()
        .p(t.space.small)
        .gap(t.space.small)
        .sovra_surface(Surface::Chrome, cx);
    sidebar = if design::is_rtl(cx) {
        sidebar.border_l_1()
    } else {
        sidebar.border_r_1()
    };
    let brand = render_brand_header(cx);
    let new_chat = render_new_chat_button(cx);
    // The rows are the scrolling list's own children, so it can bring the one
    // that holds the keyboard into view.
    let pages = render_nav_list(state, connections_summary, keys, cx);
    let history = render_chat_history_section(state, skills, history.search, history.rename, cx);
    let footer = render_sidebar_footer(state, cx);
    let divider = div().w_full().border_b_1().border_color(border);
    // A short window is shorter than the history floor plus the page list, so a
    // fixed floor would sit under the screen with no visible scroller. One list
    // then scrolls pages and conversations inside the sidebar that is on screen.
    if matches!(chrome, SidebarChrome::Short) {
        return sidebar
            .border_color(border)
            .overflow_hidden()
            .child(
                div()
                    .id("sidebar-nav-scroll")
                    .test_support()
                    .role(gpui_kit::Role::ScrollView)
                    .aria_label("Sidebar navigation")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scroll()
                    .track_scroll(&keys.scroll)
                    .child(brand)
                    .child(new_chat)
                    .children(pages)
                    .child(divider)
                    .child(history)
                    .child(footer),
            )
            .into_any_element();
    }
    sidebar
        .border_color(border)
        .overflow_hidden()
        .child(
            v_flex()
                .flex_1()
                .min_h_0()
                .w_full()
                .gap(t.space.small)
                .child(brand)
                .child(new_chat)
                .child(
                    div()
                        .id("sidebar-nav-scroll")
                        .test_support()
                        .role(gpui_kit::Role::ScrollView)
                        .aria_label("Sidebar navigation")
                        .w_full()
                        .min_h_0()
                        .flex_shrink(1.0)
                        .overflow_y_scroll()
                        .track_scroll(&keys.scroll)
                        .children(pages),
                )
                .child(divider)
                .child(history),
        )
        .child(footer)
        .into_any_element()
}

fn render_sidebar_footer(
    state: &WorkspaceState,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    v_flex()
        .flex_shrink_0()
        .w_full()
        .pt(t.space.compact)
        .gap(t.space.compact)
        .border_t_1()
        .border_color(cx.theme().border)
        // Once taken (or skipped), the tour lives only in Settings.
        .when(!state.onboarding_completed, |footer| {
            footer.child(
                design::button(
                    "sidebar-tour-btn",
                    design::chrome(cx, ChromeKey::NavTour),
                    cx,
                )
                .icon(IconName::Sparkles)
                .tooltip(design::chrome(cx, ChromeKey::NavTourHint))
                .accessibility_label(design::chrome(cx, ChromeKey::NavTour))
                .small()
                .ghost()
                .w_full()
                .on_click(cx.listener(|shell, _, _, cx| shell.start_system_tour(cx))),
            )
        })
        .child(render_user_profile(state, cx))
}

fn rail_btn(
    id: impl Into<ElementId>,
    tip: impl Into<gpui_kit::SharedString>,
    label: impl Into<gpui_kit::SharedString>,
    cx: &Context<Shell>,
) -> Button {
    let t = design::tokens(cx);
    design::button(id, "", cx)
        .tooltip(tip)
        .accessibility_label(label)
        .ghost()
        .xsmall()
        .min_h(t.layout.compact_control_height)
        .px(t.space.compact)
}

fn render_collapsed_sidebar(
    state: &WorkspaceState,
    keys: &NavKeyboard,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let link = cx.theme().link;
    let expand = rail_btn(
        "chat-history-expand-btn",
        design::chrome(cx, ChromeKey::NavExpand),
        design::chrome(cx, ChromeKey::NavExpand),
        cx,
    )
    .child(
        Icon::new(IconName::PanelLeftOpen)
            .small()
            .text_color(t.text_secondary),
    )
    .on_click(cx.listener(|shell, _, _, cx| shell.toggle_history_rail(cx)));
    let new_chat = rail_btn(
        "chat-new-btn-collapsed",
        design::chrome(cx, ChromeKey::NavNewChatHint),
        design::chrome(cx, ChromeKey::NavNewChatHint),
        cx,
    )
    .child(Icon::new(IconName::Plus).small().text_color(link))
    .on_click(cx.listener(|shell, _, window, cx| shell.start_new_chat(window, cx)));
    let profile_label = if state.user.full_name.is_empty() {
        "Account & security".to_owned()
    } else {
        format!("{} — Account & security", state.user.full_name)
    };
    let profile = rail_btn(
        "sidebar-user-profile",
        profile_label.clone(),
        profile_label,
        cx,
    )
    .child(
        h_flex()
            .size(t.layout.icon_medium)
            .items_center()
            .justify_center()
            .rounded(t.radius.pill)
            .bg(t.nav_active_background)
            .sovra_text(TextRole::Caption, cx)
            .child(state.user.initials.clone()),
    )
    .on_click(cx.listener(|shell, _, _, cx| shell.open_security_settings(None, cx)));
    let lock_btn = state.vault.enabled.then(|| {
        rail_btn("sidebar-lock-btn", "Lock Sovra", "Lock Sovra", cx)
            .disabled(state.vault.busy)
            .child(
                Icon::new(IconName::Lock)
                    .small()
                    .text_color(t.text_secondary),
            )
            .on_click(cx.listener(|shell, _, _, cx| shell.lock_vault(cx)))
    });

    let mut collapsed_sidebar = v_flex()
        .id("sovra-sidebar")
        .test_support()
        .w(t.layout.history_compact_width)
        .h_full()
        .min_h_0()
        .flex_shrink_0()
        .justify_between()
        .p(t.space.compact)
        .gap(t.space.compact)
        .items_center()
        .sovra_surface(Surface::Chrome, cx);
    collapsed_sidebar = if design::is_rtl(cx) {
        collapsed_sidebar.border_l_1()
    } else {
        collapsed_sidebar.border_r_1()
    };
    collapsed_sidebar
        .border_color(cx.theme().border)
        .child(
            v_flex()
                .id("chat-history-rail-collapsed")
                .role(gpui_kit::Role::ScrollView)
                .aria_label("Sidebar navigation")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&keys.scroll)
                .test_support()
                .items_center()
                .gap(t.space.hair)
                .child(expand)
                .child(new_chat)
                .children(NavTab::ALL.into_iter().map(|tab| {
                    let is_active = state.active_tab == tab;
                    let (id, icon) = nav_tab_meta(tab);
                    let color = if is_active { link } else { t.text_secondary };
                    rail_btn(
                        id,
                        design::chrome(cx, tab.tooltip_key()),
                        tab.label_in(&state.language),
                        cx,
                    )
                    .track_focus(keys.focus(tab))
                    .selected(is_active)
                    // The open page, for phones and screen readers.
                    .toggled(is_active)
                    .child(
                        div()
                            .id(("nav-icon", tab as usize))
                            .test_support()
                            .child(Icon::new(icon).small().text_color(color)),
                    )
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.navigate_to_tab(tab, window, cx);
                    }))
                })),
        )
        // A line says that the pages end here, and that one that is cut goes on.
        .child(
            v_flex()
                .flex_shrink_0()
                .items_center()
                .gap(t.space.hair)
                .pt(t.space.compact)
                .border_t_1()
                .border_color(cx.theme().border)
                .children(lock_btn)
                .child(profile),
        )
}

fn render_brand_header(cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .px(t.space.compact)
        .child(
            h_flex()
                .items_center()
                .gap(t.space.small)
                .child(logo("sidebar-logo", t.layout.logo_small))
                .child(div().sovra_text(TextRole::SectionTitle, cx).child("Sovra")),
        )
        .child(
            design::button("chat-history-collapse-btn", "", cx)
                .tooltip(design::chrome(cx, ChromeKey::NavCollapse))
                .accessibility_label(design::chrome(cx, ChromeKey::NavCollapse))
                .ghost()
                .small()
                .min_h(t.layout.compact_control_height)
                .px(t.space.compact)
                .child(
                    Icon::new(IconName::PanelLeftClose)
                        .small()
                        .text_color(t.text_secondary),
                )
                .on_click(cx.listener(|shell, _, _, cx| shell.toggle_history_rail(cx))),
        )
}

fn render_new_chat_button(cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    design::primary_button(
        "chat-new-btn",
        design::chrome(cx, ChromeKey::NavNewChat),
        cx,
    )
    .icon(IconName::Plus)
    .tooltip(design::chrome(cx, ChromeKey::NavNewChatHint))
    .accessibility_label(design::chrome(cx, ChromeKey::NavNewChatHint))
    .small()
    .w_full()
    .rounded(t.radius.input)
    .on_click(cx.listener(|shell, _, window, cx| shell.start_new_chat(window, cx)))
}

fn nav_tab_meta(tab: NavTab) -> (&'static str, IconName) {
    match tab {
        NavTab::Code => ("nav-code", IconName::Code),
        NavTab::Projects => ("nav-projects", IconName::Folder),
        NavTab::Chat => ("nav-chat", IconName::MessageCircle),
        NavTab::Team => ("nav-team", IconName::Users),
        NavTab::Artifacts => ("nav-artifacts", IconName::LibraryBig),
        NavTab::Schedules => ("nav-schedules", IconName::Calendar),
        NavTab::Models => ("nav-models", IconName::Box),
        NavTab::Knowledge => ("nav-knowledge", IconName::Database),
        NavTab::Skills => ("nav-skills", IconName::BookOpen),
        NavTab::Settings => ("nav-settings", IconName::Settings),
        NavTab::Connections => ("nav-connections", IconName::Link),
        NavTab::Groups => ("nav-groups", IconName::Heart),
        NavTab::Training => ("nav-training", IconName::BookOpen),
        NavTab::Plugins => ("nav-plugins", IconName::Puzzle),
        NavTab::Workflows => ("nav-workflows", IconName::Workflow),
    }
}

/// Canonical sidebar tab metadata for paired phone snapshots.
/// Keeps display order and live context badges in sync with the desktop sidebar.
pub(crate) fn nav_tabs_snapshot(
    state: &WorkspaceState,
    connections_summary: Option<&str>,
) -> serde_json::Value {
    let entries: Vec<serde_json::Value> = PRIMARY_TABS
        .into_iter()
        .chain(AI_SETUP_TABS)
        .map(|tab| {
            let mut entry = serde_json::json!({
                "id": tab.label(),
                "label": tab.label_in(&state.language),
                "active": state.active_tab == tab,
            });
            if let Some((badge, _)) = nav_context_badge(tab, state, connections_summary) {
                entry["badge"] = badge.into();
            }
            entry
        })
        .collect();
    serde_json::Value::Array(entries)
}

fn nav_context_badge(
    tab: NavTab,
    state: &WorkspaceState,
    connections_summary: Option<&str>,
) -> Option<(String, bool)> {
    match tab {
        NavTab::Models
            if state.models_loaded && !state.has_active_llm && !state.group_can_answer =>
        {
            Some((
                sovra_core::models::chrome(&state.language, ChromeKey::NavSetupBadge).to_owned(),
                true,
            ))
        }
        NavTab::Groups if state.group_unread > 0 => Some((state.group_unread.to_string(), true)),
        // Coding agents waiting for the person or interrupted, wherever they are in Sovra.
        NavTab::Code => {
            let waiting = crate::code_view::waiting_for_you(&state.code.board);
            (waiting > 0).then(|| (waiting.to_string(), true))
        }
        NavTab::Artifacts => {
            let count = state.artifacts.library_count(&state.projects);
            (count > 0).then(|| (count.to_string(), false))
        }
        NavTab::Schedules if !state.schedules.is_empty() => {
            Some((state.schedules.len().to_string(), false))
        }
        // A count of every linked catalogue kind. Zero hides the mark.
        NavTab::Connections => connections_summary.map(|summary| (summary.to_owned(), true)),
        _ => None,
    }
}

/// The rows of the page list, in order: the main pages, the setup group's
/// heading, then the setup pages ([`NavKeyboard::row`] counts them the same way).
/// Each row after the first keeps a hair's gap above it.
fn render_nav_list(
    state: &WorkspaceState,
    connections_summary: Option<&str>,
    keys: &NavKeyboard,
    cx: &mut Context<Shell>,
) -> Vec<AnyElement> {
    let t = design::tokens(cx);
    let active = state.active_tab;
    let tour = state.tour_step.map(|s| (s.target_tab(), s.step_number()));
    let page = |tab: NavTab, cx: &mut Context<Shell>| {
        let spot = tour
            .filter(|(t_tab, _)| *t_tab == tab)
            .map(|(_, n)| format!("Step {n}"));
        render_nav_item(
            tab,
            tab == active,
            spot,
            nav_context_badge(tab, state, connections_summary),
            keys,
            cx,
        )
        .into_any_element()
    };
    let mut rows: Vec<AnyElement> = PRIMARY_TABS.into_iter().map(|tab| page(tab, cx)).collect();
    rows.push(
        div()
            .id("sidebar-group-ai-setup")
            .test_support()
            .px(t.space.small)
            .pt(t.space.snug)
            .pb(t.space.hair)
            .sovra_text(TextRole::Caption, cx)
            .text_color(cx.theme().muted_foreground)
            .child(design::chrome(cx, ChromeKey::NavGroupAiSetup))
            .into_any_element(),
    );
    rows.extend(AI_SETUP_TABS.into_iter().map(|tab| page(tab, cx)));
    rows.into_iter()
        .enumerate()
        .map(|(at, row)| {
            div()
                .w_full()
                .when(at > 0, |spaced| spaced.mt(t.space.hair))
                .child(row)
                .into_any_element()
        })
        .collect()
}

fn badge_pill(
    id: (&'static str, usize),
    text: String,
    bg: Hsla,
    fg: Hsla,
    cx: &Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    div()
        .id(id)
        .test_support()
        .aria_label(text.clone())
        .max_w(t.layout.filter_width)
        .min_w_0()
        .flex_shrink(1.)
        .px(t.space.compact)
        .py(t.space.hair)
        .rounded(t.radius.pill)
        .bg(bg)
        .sovra_text(TextRole::Caption, cx)
        .text_color(fg)
        .truncate()
        .child(text)
}

fn render_nav_item(
    tab: NavTab,
    is_active: bool,
    spotlight_badge: Option<String>,
    context_badge: Option<(String, bool)>,
    keys: &NavKeyboard,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let (fg, link) = (cx.theme().foreground, cx.theme().link);
    let (id, icon) = nav_tab_meta(tab);
    let tooltip = design::chrome(cx, tab.tooltip_key());
    let label = design::chrome(cx, tab.chrome_key());
    let text_fg = if is_active { fg } else { t.text_secondary };
    let icon_color = if is_active || spotlight_badge.is_some() {
        link
    } else {
        t.text_secondary
    };
    let idx = tab as usize;
    let ctx_pill = spotlight_badge
        .is_none()
        .then_some(context_badge)
        .flatten()
        .map(|(txt, hi)| {
            let (bg, col) = if hi {
                (t.nav_active_background, link)
            } else {
                (t.subtle, t.text_secondary)
            };
            badge_pill(("nav-context-badge", idx), txt, bg, col, cx)
        });
    let spot_pill = spotlight_badge.map(|txt| {
        badge_pill(
            ("nav-spotlight-badge", idx),
            txt,
            t.nav_active_background,
            link,
            cx,
        )
    });

    design::button(id, "", cx)
        .tooltip(tooltip)
        .accessibility_label(label)
        .track_focus(keys.focus(tab))
        .ghost()
        .small()
        .min_h(t.layout.navigation_height)
        .selected(is_active)
        // The open page, for phones and screen readers.
        .toggled(is_active)
        .w_full()
        .px(t.space.small)
        .items_center()
        .justify_start()
        .gap(t.space.small)
        .rounded(t.radius.input)
        .text_color(text_fg)
        .child({
            let mut row = h_flex()
                .w_full()
                .justify_start()
                .items_center()
                .gap(t.space.small);
            if design::is_rtl(cx) {
                row = row.flex_row_reverse();
            }
            row.child(
                div()
                    .id(("nav-icon", idx))
                    .test_support()
                    .child(Icon::new(icon).small().text_color(icon_color)),
            )
            .child(
                div()
                    .id(("nav-label", idx))
                    .test_support()
                    .flex_1()
                    .truncate()
                    .child(label),
            )
            .children(spot_pill)
            .children(ctx_pill)
        })
        .on_click(cx.listener(move |shell, _, window, cx| {
            shell.navigate_to_tab(tab, window, cx);
        }))
}

fn render_user_profile(
    state: &WorkspaceState,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let subtitle = if state
        .auth
        .session()
        .is_some_and(sovra_core::auth::AuthSession::is_guest)
    {
        "Guest"
    } else if state.vault.enabled {
        "Encrypted · Account"
    } else {
        "Account & security"
    };
    let avatar = h_flex()
        .size(t.layout.profile_avatar)
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded(t.radius.pill)
        .bg(t.nav_active_background)
        .sovra_text(TextRole::Caption, cx)
        .text_color(cx.theme().link)
        .child(state.user.initials.clone());
    let labels = v_flex()
        .min_w_0()
        .flex_1()
        .child(
            div()
                .sovra_text(TextRole::Caption, cx)
                .truncate()
                .child(state.user.full_name.clone()),
        )
        .child(
            div()
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .truncate()
                .child(subtitle),
        );

    h_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .gap(t.space.compact)
        .child(
            design::button("sidebar-user-profile", "", cx)
                .tooltip("Account & security")
                .accessibility_label("Account & security")
                .ghost()
                .h_auto()
                .flex_1()
                .min_w_0()
                .items_center()
                .justify_between()
                .p(t.space.compact)
                .rounded(t.radius.input)
                .child(
                    h_flex()
                        .items_center()
                        .min_w_0()
                        .flex_1()
                        .gap(t.space.small)
                        .child(avatar)
                        .child(labels),
                )
                .on_click(cx.listener(|shell, _, _, cx| shell.open_security_settings(None, cx))),
        )
        .when(state.vault.enabled, |row| {
            row.child(
                design::button("sidebar-lock-btn", "", cx)
                    .tooltip("Lock Sovra")
                    .accessibility_label("Lock Sovra")
                    .disabled(state.vault.busy)
                    .ghost()
                    .small()
                    .min_h(t.layout.compact_control_height)
                    .px(t.space.compact)
                    .child(
                        Icon::new(IconName::Lock)
                            .small()
                            .text_color(t.text_secondary),
                    )
                    .on_click(cx.listener(|shell, _, _, cx| shell.lock_vault(cx))),
            )
        })
}
