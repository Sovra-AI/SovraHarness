//! Left group rail (desktop two-pane workspace) and compact top group switcher
//! (narrow windows). Clicking `+ Start or Join` opens a non-destructive modal
//! without clearing the currently viewed group.

use gpui_kit::component::{
    ActiveTheme as _, Selectable as _, Sizable as _, button::ButtonVariants as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div,
    prelude::FluentBuilder as _,
};
use sovra_core::group::{GroupCommand, GroupSummary};

use crate::design::{self, SovraStyled as _, Surface, TextRole};
use crate::models_view::{ModelsView, caption};

use super::send;

fn group_initial(name: &str) -> String {
    name.chars()
        .find(|ch| ch.is_alphanumeric())
        .map_or_else(|| "G".to_owned(), |ch| ch.to_uppercase().to_string())
}

fn unread_pill(id: (&'static str, usize), count: usize, cx: &Context<ModelsView>) -> AnyElement {
    let t = design::tokens(cx);
    let label = count.to_string();
    div()
        .id(id)
        .test_support()
        .aria_label(format!("{count} new"))
        .px(t.space.compact)
        .py(t.space.hair)
        .rounded(t.radius.pill)
        .bg(cx.theme().primary)
        .sovra_text(TextRole::Caption, cx)
        .text_color(cx.theme().primary_foreground)
        .child(label)
        .into_any_element()
}

fn rail_row(index: usize, summary: &GroupSummary, cx: &mut Context<ModelsView>) -> AnyElement {
    let t = design::tokens(cx);
    let id = summary.group;
    let active = summary.shown;
    let sub = if summary.total_peers == 0 {
        if summary.people == 1 {
            "1 computer · link another".to_owned()
        } else {
            format!("{} people · 1 computer", summary.people)
        }
    } else {
        let online_total = summary.online_peers.saturating_add(1);
        let total_devices = summary.total_peers.saturating_add(1);
        format!("{online_total} of {total_devices} online")
    };
    let avatar_bg = if active { cx.theme().primary } else { t.subtle };
    let avatar_fg = if active {
        cx.theme().primary_foreground
    } else {
        cx.theme().foreground
    };
    let mut row = h_flex()
        .id(("groups-rail-item", index))
        .role(gpui_kit::Role::Button)
        .aria_label(summary.spoken())
        .test_support()
        .cursor_pointer()
        .w_full()
        .min_w_0()
        .items_center()
        .gap(t.space.small)
        .p(t.space.compact)
        .rounded(t.radius.button)
        .when(active, |row| row.sovra_surface(Surface::NavActive, cx))
        .when(!active, |row| row.bg(cx.theme().transparent))
        .hover(|s| s.bg(t.subtle))
        .focus(|s| s.border_1().border_color(cx.theme().ring))
        .on_key_down(
            cx.listener(move |view, event: &gpui_kit::KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space")
                    && !event.keystroke.modifiers.modified()
                {
                    view.groups_form.start_or_join_modal = false;
                    view.groups_form.invite_modal = false;
                    send(GroupCommand::Switch { group: id }, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }),
        )
        .on_click(cx.listener(move |view, _, _, cx| {
            view.groups_form.start_or_join_modal = false;
            view.groups_form.invite_modal = false;
            send(GroupCommand::Switch { group: id }, cx);
            cx.notify();
        }));
    row = row
        .child(
            div()
                .flex_shrink_0()
                .w(t.layout.icon_tile)
                .h(t.layout.icon_tile)
                .rounded(t.radius.button)
                .bg(avatar_bg)
                .flex()
                .items_center()
                .justify_center()
                .sovra_text(TextRole::Body, cx)
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(avatar_fg)
                .child(group_initial(&summary.name)),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .sovra_text(TextRole::Body, cx)
                        .font_weight(if active {
                            gpui_kit::FontWeight::SEMIBOLD
                        } else {
                            gpui_kit::FontWeight::MEDIUM
                        })
                        .child(summary.name.clone()),
                )
                .child(caption(sub, cx).truncate()),
        )
        .children(
            (summary.new > 0).then(|| unread_pill(("groups-rail-unread", index), summary.new, cx)),
        );
    row.into_any_element()
}

impl ModelsView {
    /// Persistent left rail shown on large desktop windows (`>= WidthClass::Large`).
    pub(super) fn render_group_rail(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let list = &self.groups.memberships;
        v_flex()
            .id("groups-rail")
            .test_support()
            .flex_shrink_0()
            .w(t.layout.inspector_width)
            .min_w_0()
            .h_full()
            .gap(t.space.small)
            .p(t.space.small)
            .sovra_surface(Surface::Subtle, cx)
            .child(
                div()
                    .px(t.space.hair)
                    .sovra_text(TextRole::Caption, cx)
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(t.text_secondary)
                    .child("Your groups"),
            )
            .child(
                v_flex()
                    .id("groups-rail-list")
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .gap(t.space.hair)
                    .overflow_y_scroll()
                    .children(
                        list.iter()
                            .enumerate()
                            .map(|(index, summary)| rail_row(index, summary, cx)),
                    ),
            )
            .child(
                design::button("groups-start-or-join", "+ Start or Join", cx)
                    .small()
                    .w_full()
                    .accessibility_label("Start a new group or join one with a link or code")
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.groups_form.setup = super::Setup::Choose;
                        view.groups_form.start_or_join_modal = true;
                        view.groups_form.invite_modal = false;
                        view.groups_form.modal_focus.focus(window, cx);
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    /// Compact horizontal switcher pill strip shown on narrow panes (`< Large`).
    pub(super) fn render_compact_switcher(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let list = &self.groups.memberships;
        h_flex()
            .id("groups-compact-switcher")
            .test_support()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.compact)
            .children(list.iter().enumerate().map(|(index, summary)| {
                let id = summary.group;
                let label = if summary.new > 0 {
                    format!("{} ({})", summary.name, summary.new)
                } else {
                    summary.name.clone()
                };
                design::button(("groups-switch", index), label, cx)
                    .small()
                    .selected(summary.shown)
                    .toggled(summary.shown)
                    .accessibility_label(summary.spoken())
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.groups_form.start_or_join_modal = false;
                        view.groups_form.invite_modal = false;
                        send(GroupCommand::Switch { group: id }, cx);
                        cx.notify();
                    }))
            }))
            .child(
                design::button("groups-start-or-join-compact", "+ Start or Join", cx)
                    .small()
                    .ghost()
                    .accessibility_label("Start a new group or join one")
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.groups_form.setup = super::Setup::Choose;
                        view.groups_form.start_or_join_modal = true;
                        view.groups_form.invite_modal = false;
                        view.groups_form.modal_focus.focus(window, cx);
                        cx.notify();
                    })),
            )
            .into_any_element()
    }
}
