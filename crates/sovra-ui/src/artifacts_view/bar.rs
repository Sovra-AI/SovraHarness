//! The glass bar over the page, and the panels that open from it. What a
//! person came for runs on underneath and stays on plain ground.

use gpui_kit::component::{button::ButtonVariants as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Context, Div, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent,
    MouseDownEvent, ParentElement as _, Rems, Role, ScrollHandle, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, Window, div, prelude::FluentBuilder as _,
};

use super::ArtifactsView;
use crate::design::{self, SovraStyled as _, Surface, TextRole, library::LIBRARY};

/// A bar floats while it and the space around it take at most one part in so
/// many of the page's height.
const PARTS: f32 = 4.;

/// Where the bar and what opens from it are, and how large.
pub(super) struct Bar {
    /// Across and down, in points: see [`design::room_points_probe`].
    size: Option<(u16, u16)>,
    page: Option<(u16, u16)>,
    pub(super) filters_at: design::Spot,
    pub(super) scope_at: design::Spot,
    /// The open panel: it takes the keyboard, so Escape leaves it.
    pub(super) panel: FocusHandle,
    /// The two buttons, which the keyboard goes back to.
    pub(super) filters_button: FocusHandle,
    pub(super) scope_button: FocusHandle,
    scroll: ScrollHandle,
}

impl Bar {
    pub(super) fn new(cx: &App) -> Self {
        Self {
            size: None,
            page: None,
            filters_at: design::Spot::default(),
            scope_at: design::Spot::default(),
            panel: cx.focus_handle(),
            filters_button: cx.focus_handle(),
            scope_button: cx.focus_handle(),
            scroll: ScrollHandle::new(),
        }
    }

    /// How much of the page the bar takes while it floats, with `margin` above
    /// and below it. In a low window or with large text it would hide too much,
    /// and scrolls away with the page.
    pub(super) fn floats(&self, margin: Rems) -> Option<Rems> {
        let ((_, bar), (_, page)) = (self.size?, self.page?);
        let high = design::from_points(bar) + margin + margin;
        (high.0 * PARTS <= design::from_points(page).0).then_some(high)
    }
}

impl ArtifactsView {
    /// Opens a panel from its start, and gives it the keyboard.
    pub(super) fn enter_panel(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.bar.scroll.set_offset(gpui_kit::Point::default());
        self.bar.panel.focus(window, cx);
    }

    /// Closes the open panel. The keyboard goes back to the button it came from.
    pub(super) fn leave_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let button = if self.projects.choose_scope {
            &self.bar.scope_button
        } else {
            &self.bar.filters_button
        };
        let button = button.clone();
        let closed = self.projects.close_panels();
        if closed {
            button.focus(window, cx);
        }
        closed
    }

    /// Notes how much room the page has. A child of the page's own ground.
    pub(super) fn page_probe(cx: &Context<Self>) -> impl IntoElement + use<> {
        design::room_points_probe(cx, |view: &mut Self| &mut view.bar.page)
    }

    /// The one row of controls over a page: `lead` at its start and `rest` at
    /// its end, one under the other where they do not fit.
    pub(super) fn glass_bar(
        lead: impl IntoElement,
        rest: impl IntoElement,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        h_flex()
            .id("artifact-bar")
            .test_support()
            .role(Role::Toolbar)
            .aria_label("Artifacts tools")
            .relative()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(t.space.small)
            .px(t.space.medium)
            .py(t.space.small)
            .sovra_surface(Surface::Glass, cx)
            .rounded(t.radius.panel)
            // The wheel still moves the page. A press stays on the bar.
            .block_mouse_except_scroll()
            .child(lead)
            .child(rest)
            .child(design::room_points_probe(cx, |view: &mut Self| {
                &mut view.bar.size
            }))
            .into_any_element()
    }

    /// Puts `bar` over the page.
    pub(super) fn afloat(bar: AnyElement, cx: &Context<Self>) -> Div {
        let t = design::tokens(cx);
        div().absolute().top_0().left_0().right_0().child(
            div().w_full().p(t.space.medium).child(
                div()
                    .w_full()
                    .max_w(t.layout.page_width)
                    .mx_auto()
                    .child(bar),
            ),
        )
    }

    /// A panel that opens at a button of the bar. **Done**, Escape and a press
    /// outside close it: with large text it can cover its own button.
    pub(super) fn glass_panel(
        &self,
        id: &'static str,
        label: &'static str,
        at: &design::Spot,
        inside: impl IntoElement,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let rem = window.rem_size();
        let gap = t.space.small.to_pixels(rem);
        let margin = t.board.popup_margin.to_pixels(rem);
        let button = at.clone();
        let mut panel = v_flex()
            .id(id)
            .test_support()
            .role(Role::Group)
            .aria_label(label)
            .track_focus(&self.bar.panel)
            .tab_group()
            .occlude()
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && view.leave_panel(window, cx) {
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .w(LIBRARY.panel)
            .overflow_y_scroll()
            .p(t.space.medium)
            .sovra_surface(Surface::Glass, cx)
            .rounded(t.radius.panel)
            .on_mouse_down_out(cx.listener(move |view, event: &MouseDownEvent, _, cx| {
                // A press on the button closes it by itself.
                if !button
                    .get()
                    .is_some_and(|button| button.contains(&event.position))
                {
                    view.projects.close_panels();
                    cx.notify();
                }
            }))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(t.space.small)
                    .child(
                        div()
                            .min_w_0()
                            .sovra_text(TextRole::SectionTitle, cx)
                            .child(label),
                    )
                    .child(
                        design::button("library-panel-done", "Done", cx)
                            .ghost()
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.leave_panel(window, cx);
                                cx.notify();
                            }))
                            .map(design::in_sight),
                    ),
            )
            .child(inside);
        if let Some(page) = self.more.page.get() {
            let room = page.size.height - margin * 2.;
            // Under its button where that leaves it a useful height.
            let under = at.get().map_or(room, |button| {
                page.bottom() - margin - gap - button.bottom()
            });
            let least = LIBRARY.picture.to_pixels(rem);
            panel = panel
                .max_w(page.size.width - margin * 2.)
                .max_h(if under >= least { under } else { room });
        }
        design::popup(
            at,
            &self.more.page,
            design::PopupSide::Right,
            gap,
            margin,
            design::follows_keyboard(&self.bar.scroll, panel),
        )
        .into_any_element()
    }
}
