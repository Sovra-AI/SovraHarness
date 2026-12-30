//! **⋯**: everything that can be done with a workflow besides running it and
//! working on it.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, button::ButtonVariants as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, KeyDownEvent, MouseDownEvent,
    ParentElement as _, Pixels, Role, SharedString, StatefulInteractiveElement as _, Styled,
    TestSupportExt as _, Window, div,
};
use sovra_core::workflow_desk::{DeskCommand, WorkflowView};

use super::{Sheet, WorkflowPane};
use crate::design::{self, PopupSide, SovraStyled as _, TextRole};
use crate::workflow_panel::parts::pressed_once;

/// One line of the menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Item {
    Undo,
    Redo,
    TestRun,
    PastRuns,
    Versions,
    CanDo,
    Copy,
    Delete,
}

impl Item {
    /// The groups they stand in, in this order.
    const GROUPS: [&'static [Self]; 3] = [
        &[Self::Undo, Self::Redo],
        &[Self::TestRun, Self::PastRuns, Self::Versions, Self::CanDo],
        &[Self::Copy, Self::Delete],
    ];

    const fn id(self) -> &'static str {
        match self {
            Self::Undo => "workflow-undo",
            Self::Redo => "workflow-redo",
            Self::TestRun => "workflow-try",
            Self::PastRuns => "workflow-past-runs",
            Self::Versions => "workflow-versions",
            Self::CanDo => "workflow-can-do",
            Self::Copy => "workflow-copy",
            Self::Delete => "workflow-delete",
        }
    }

    const fn words(self) -> &'static str {
        match self {
            Self::Undo => "Undo",
            Self::Redo => "Redo",
            Self::TestRun => "Test run, nothing changes",
            Self::PastRuns => "Past runs",
            Self::Versions => "Earlier versions",
            Self::CanDo => "What it is allowed to do",
            Self::Copy => "Make a copy",
            Self::Delete => "Delete",
        }
    }

    const fn icon(self) -> IconName {
        match self {
            Self::Undo => IconName::Undo2,
            Self::Redo => IconName::Redo2,
            Self::TestRun => IconName::FlaskConical,
            Self::PastRuns => IconName::Clock,
            Self::Versions => IconName::Layers,
            Self::CanDo => IconName::ShieldCheck,
            Self::Copy => IconName::Copy,
            Self::Delete => IconName::Trash,
        }
    }
}

impl WorkflowPane {
    fn choose(&mut self, item: Item, cx: &mut Context<Self>) {
        self.menu_open = false;
        self.fresh.clear();
        self.keyboard = Some(super::Keyboard::Pane);
        match item {
            Item::Undo => self.undo(cx),
            Item::Redo => self.ask(|id| DeskCommand::Redo { id }, cx),
            Item::TestRun => self.press_test(cx),
            Item::PastRuns => self.open_past_runs(cx),
            Item::Versions => self.open_sheet(
                Sheet::Versions {
                    restore: None,
                    looked_into: None,
                },
                cx,
            ),
            Item::CanDo => self.open_sheet(Sheet::CanDo, cx),
            Item::Copy => {
                let shell = self.shell.clone();
                if let Some(definition) = self.open_view(cx).map(|view| view.definition.clone()) {
                    // The copy opens in this pane, which the shell does.
                    cx.defer(move |cx| {
                        shell
                            .update(cx, |shell, cx| shell.copy_workflow(&definition, cx))
                            .ok();
                    });
                }
            }
            Item::Delete => self.open_sheet(Sheet::Delete { sure: false }, cx),
        }
        cx.notify();
    }

    fn may(&self, item: Item, view: &WorkflowView, cx: &Context<Self>) -> bool {
        let working = self.drawn.is_working();
        match item {
            Item::Undo => view.can_undo && working,
            Item::Redo => view.can_redo && working,
            Item::TestRun => {
                view.report.errors().next().is_none()
                    && !self.running.is_pressed()
                    && !self.watching_one_go(cx)
            }
            Item::PastRuns | Item::Versions | Item::CanDo | Item::Copy | Item::Delete => true,
        }
    }

    pub(super) fn menu(
        &self,
        view: &WorkflowView,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if !self.menu_open {
            return None;
        }
        let t = design::tokens(cx);
        let b = &t.board;
        let rem = window.rem_size();
        let margin = b.popup_margin.to_pixels(rem);
        let tallest = self
            .whole
            .get()
            .map_or(Pixels::MAX, |pane| pane.size.height - margin * 2.);
        let at = self.menu_at.clone();
        let held = if cfg!(target_os = "macos") {
            "\u{2318} "
        } else {
            "Ctrl "
        };
        let line = |item: Item| {
            let ink = match item {
                Item::Delete => b.failed,
                Item::Undo
                | Item::Redo
                | Item::TestRun
                | Item::PastRuns
                | Item::Versions
                | Item::CanDo
                | Item::Copy => cx.theme().foreground,
            };
            let keys = match item {
                Item::Undo => Some(format!("{held}Z")),
                Item::Redo => Some(format!("{held}Y")),
                Item::TestRun
                | Item::PastRuns
                | Item::Versions
                | Item::CanDo
                | Item::Copy
                | Item::Delete => None,
            };
            Styled::rounded(design::button(item.id(), "", cx), b.tile_small_radius)
                .ghost()
                .w_full()
                .h_auto()
                .min_h(b.option_height)
                .px(t.space.small)
                .justify_start()
                .disabled(!self.may(item, view, cx))
                .role(Role::MenuItem)
                .accessibility_label(item.words())
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap(t.space.small)
                        .items_center()
                        .child(
                            Icon::new(item.icon())
                                .size(b.icon)
                                .flex_shrink_0()
                                .text_color(if item == Item::Delete {
                                    ink
                                } else {
                                    t.text_secondary
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_left()
                                .whitespace_normal()
                                .sovra_text(TextRole::Body, cx)
                                .text_color(ink)
                                .child(item.words()),
                        )
                        .children(keys.map(|keys| {
                            div()
                                .flex_shrink_0()
                                .sovra_text(TextRole::Caption, cx)
                                .text_color(t.text_secondary)
                                .child(SharedString::from(keys))
                        })),
                )
                .on_click(pressed_once(
                    cx.listener(move |pane, _, _, cx| pane.choose(item, cx)),
                ))
                .map(design::in_sight)
        };
        let menu = v_flex()
            .id("workflow-menu")
            .test_support()
            .role(Role::Menu)
            .aria_label("More you can do with this workflow")
            .track_focus(&self.menu_focus)
            .tab_group()
            .occlude()
            .w(b.menu_width)
            .max_h(tallest)
            .overflow_y_scroll()
            .p(t.space.compact)
            .rounded(b.menu_radius)
            .border_1()
            .border_color(b.line)
            .bg(b.raise)
            .shadow(b.popup_shadow.clone())
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "down" => window.focus_next(cx),
                    "up" => window.focus_prev(cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .on_mouse_down_out(cx.listener(move |pane, event: &MouseDownEvent, _, cx| {
                // A press on ⋯ closes it by itself.
                if event.click_count == 1
                    && !at
                        .get()
                        .is_some_and(|button| button.contains(&event.position))
                {
                    pane.menu_open = false;
                    cx.notify();
                }
            }))
            .children(Item::GROUPS.iter().enumerate().flat_map(|(at, group)| {
                let between = (at > 0).then(|| {
                    div()
                        .w_full()
                        .my(t.space.compact)
                        .border_t_1()
                        .border_color(b.line)
                        .into_any_element()
                });
                between
                    .into_iter()
                    .chain(group.iter().map(|item| line(*item).into_any_element()))
            }));
        Some(
            design::popup(
                &self.menu_at,
                &self.whole,
                PopupSide::Right,
                t.space.compact.to_pixels(rem),
                margin,
                menu,
            )
            .into_any_element(),
        )
    }
}
