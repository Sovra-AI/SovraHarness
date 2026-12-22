//! What a step in the open conversation waits for, whole, in a room of its own above
//! its answers: the words of it and every change it would make. It can be read to the
//! end with the keyboard, and says so while some of it is below what shows.

use std::collections::HashMap;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, button::ButtonVariants as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, Context, FocusHandle, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Pixels, Role, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, Window, div, point,
};
use sovra_core::code::{CodeCall, plain, readout};

use super::agents::caption;
use super::transcript::diff_rows;
use super::{CodeView, PaneLineDown, PaneLineUp, PanePageDown, PanePageUp};
use crate::design::{self, SovraStyled as _, TextRole};

/// Said while some of a request is below what shows.
pub(super) const MORE: &str =
    "There is more of this. Scroll, or press the Down arrow, to read it all.";
/// The share of the conversation's height a request may take: its answers stay near it.
const SHARE: f32 = 0.6;

/// Where each waiting step is scrolled to, and its keyboard focus, by call.
#[derive(Default)]
pub(super) struct Rooms(HashMap<String, Room>);

#[derive(Clone)]
struct Room {
    scroll: ScrollHandle,
    focus: FocusHandle,
}

impl Rooms {
    /// Forgets steps that wait no more.
    pub(super) fn keep(&mut self, waits: impl Fn(&str) -> bool) {
        self.0.retain(|call, _| waits(call));
    }
}

/// Whether some of what `scroll` holds is below what shows.
pub(super) fn more_below(scroll: &ScrollHandle, line: Pixels) -> bool {
    let slack = line * 0.25;
    scroll.max_offset().y > slack && scroll.offset().y > -(scroll.max_offset().y - slack)
}

/// Moves `scroll` by a line, or by what shows less a little of it to go on from.
pub(super) fn scroll_by(scroll: &ScrollHandle, down: bool, page: bool, line: Pixels) {
    let step = if page {
        let height = scroll.bounds().size.height;
        (height - line.min(height * 0.2)).max(line)
    } else {
        line
    };
    let mut offset = scroll.offset();
    offset.y = if down {
        offset.y - step
    } else {
        offset.y + step
    }
    .max(-scroll.max_offset().y)
    .min(Pixels::ZERO);
    scroll.set_offset(offset);
}

impl CodeView {
    /// Up, Down, Page Up and Page Down in what a step waits for. It is brought onto the
    /// screen first, so what is scrolled to is seen.
    fn read_waiting(
        &self,
        call_id: &str,
        down: bool,
        page: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(room) = self.waiting.borrow().0.get(call_id).cloned() else {
            return;
        };
        let line = design::tokens(cx)
            .layout
            .control_height
            .to_pixels(window.rem_size());
        let (shown, around) = (room.scroll.bounds(), self.scroll.bounds());
        let offset = self.scroll.offset();
        if shown.top() < around.top() {
            self.scroll
                .set_offset(point(offset.x, offset.y + around.top() - shown.top()));
        } else if shown.bottom() > around.bottom() {
            self.scroll
                .set_offset(point(offset.x, offset.y + around.bottom() - shown.bottom()));
        }
        scroll_by(&room.scroll, down, page, line);
        cx.notify();
    }

    /// What a waiting step asks to do, exactly, behind **Show details**: the plain
    /// sentence above it is what most people need. It opens by itself when something
    /// in it is hidden or left out, so a warning is never one press away.
    pub(super) fn waiting_details(
        &self,
        session_id: &str,
        call: &CodeCall,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let key = format!("details:{session_id}:{}", call.call_id);
        let warns = call.change.is_some()
            || call.asks_at_length()
            || !call.change_notes().is_empty()
            || sovra_core::code::visible::hides_something(&call.asked());
        let open = warns != self.expanded.contains(&key);
        let toggle = design::button(
            SharedString::from(format!("code-call-details-{}", call.call_id)),
            if open {
                plain::HIDE_DETAILS
            } else {
                plain::SHOW_DETAILS
            },
            cx,
        )
        .ghost()
        .small()
        .icon(if open {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        })
        .accessibility_label(if open {
            "Hide the exact step".to_owned()
        } else {
            "Show the exact step it asks to take".to_owned()
        })
        .on_click(cx.listener(move |view, _, _, cx| {
            if !view.expanded.remove(&key) {
                view.expanded.insert(key.clone());
            }
            cx.notify();
        }));
        let mut details = v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .child(h_flex().w_full().min_w_0().child(toggle));
        if open {
            details = details.child(self.waiting_step(call, window, cx).unwrap_or_else(|| {
                div()
                    .id(SharedString::from(format!(
                        "code-call-request-{}",
                        call.call_id
                    )))
                    .test_support()
                    .role(Role::Note)
                    .aria_label(readout::request_text(call))
                    .w_full()
                    .min_w_0()
                    .px(t.space.small)
                    .py(t.space.small)
                    .rounded(t.radius.small)
                    .bg(t.code_background)
                    .whitespace_normal()
                    .font_family(cx.theme().mono_font_family.clone())
                    .sovra_text(TextRole::Caption, cx)
                    .child(call.asked())
                    .into_any_element()
            }));
        }
        details.into_any_element()
    }

    /// Everything a waiting step asks to do, with what the person should know about it
    /// before answering. `None` when its row already says it all.
    pub(super) fn waiting_step(
        &self,
        call: &CodeCall,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let at_length = call.asks_at_length();
        if !at_length && call.change.is_none() {
            return None;
        }
        let t = design::tokens(cx);
        let id = &call.call_id;
        let known = self.waiting.borrow().0.get(id).cloned();
        let room = known.unwrap_or_else(|| {
            // Measured when this frame is laid out; the next one can say so if there is
            // more of it than shows.
            let page = cx.entity().downgrade();
            window.on_next_frame(move |_, cx| {
                page.update(cx, |_, cx| cx.notify()).ok();
            });
            let room = Room {
                scroll: ScrollHandle::new(),
                focus: cx.focus_handle().tab_index(0).tab_stop(true),
            };
            self.waiting.borrow_mut().0.insert(id.clone(), room.clone());
            room
        });
        let line = t.layout.control_height.to_pixels(window.rem_size());
        let tallest = t.diff.max_height.to_pixels(window.rem_size());
        let around = self.scroll.bounds().size.height;
        let height = if around > Pixels::ZERO {
            // A short window at large text sizes must still fit this scroll
            // area inside the conversation so the full request can be read.
            tallest.min((around * SHARE).max(line * 1.5)).min(around)
        } else {
            tallest
        };
        let mut what = v_flex().w_full().min_w_0().gap(t.space.small);
        if at_length {
            what = what.child(
                div()
                    .id(SharedString::from(format!("code-call-request-{id}")))
                    .test_support()
                    .role(Role::Note)
                    .aria_label(readout::request_text(call))
                    .w_full()
                    .min_w_0()
                    .px(t.space.small)
                    .whitespace_normal()
                    .font_family(cx.theme().mono_font_family.clone())
                    .sovra_text(TextRole::Caption, cx)
                    .child(call.asked()),
            );
        }
        let several = !call.more_changes.is_empty();
        for (index, change) in call.changes().enumerate() {
            if several {
                // A patch: each file under its own name.
                what = what.child(
                    caption(
                        sovra_core::code::visible::visible(&change.path).into_owned(),
                        cx,
                    )
                    .px(t.space.small)
                    .font_family(cx.theme().mono_font_family.clone()),
                );
            }
            what = what.child(
                div()
                    .id(SharedString::from(format!("code-call-change-{id}-{index}")))
                    .test_support()
                    .role(Role::Figure)
                    .aria_label(readout::change_text(change))
                    .w_full()
                    .min_w_0()
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_size(cx.theme().mono_font_size)
                    .child(diff_rows(change, cx)),
            );
        }
        let mut body = div()
            .id(SharedString::from(format!("code-call-waiting-{id}")))
            .test_support()
            .w_full()
            .min_w_0()
            .max_h(height)
            .overflow_y_scroll()
            .track_scroll(&room.scroll)
            .rounded(t.radius.small)
            .border_1()
            .border_color(t.material_border)
            .bg(t.code_background)
            .py(t.space.small)
            .child(what);
        // A stop for the keyboard only where there is something to scroll.
        if room.scroll.max_offset().y > Pixels::ZERO {
            let ring = cx.theme().ring;
            let scrolls = |down, page| {
                let id = id.clone();
                move |view: &mut Self, window: &Window, cx: &mut Context<Self>| {
                    view.read_waiting(&id, down, page, window, cx);
                }
            };
            let (up, down) = (scrolls(false, false), scrolls(true, false));
            let (page_up, page_down) = (scrolls(false, true), scrolls(true, true));
            body = body
                .track_focus(&room.focus)
                .key_context("CodeWaitingStep")
                .role(Role::Group)
                .aria_label("All of what it asks to do")
                .focus(|style| style.border_color(ring))
                .on_action(
                    cx.listener(move |view, _: &PaneLineUp, window, cx| up(view, window, cx)),
                )
                .on_action(
                    cx.listener(move |view, _: &PaneLineDown, window, cx| down(view, window, cx)),
                )
                .on_action(
                    cx.listener(move |view, _: &PanePageUp, window, cx| page_up(view, window, cx)),
                )
                .on_action(cx.listener(move |view, _: &PanePageDown, window, cx| {
                    page_down(view, window, cx);
                }));
        }
        let notes = call.change_notes();
        Some(
            v_flex()
                .w_full()
                .min_w_0()
                .gap(t.space.compact)
                .child(body)
                .children(more_below(&room.scroll, line).then(|| {
                    // Not labelled as a note: a phone reads the notes under a step as
                    // what Sovra says about it, and has no arrow keys.
                    caption(MORE, cx)
                        .id(SharedString::from(format!("code-call-more-{id}")))
                        .test_support()
                }))
                .children(
                    (!notes.is_empty())
                        .then(|| note(format!("code-call-change-notes-{id}"), notes.join(" "), cx)),
                )
                .into_any_element(),
        )
    }
}

/// Sovra's own words about what is asked, apart from what the agent wrote.
pub(super) fn note(id: String, words: String, cx: &mut Context<CodeView>) -> AnyElement {
    caption(words.clone(), cx)
        .id(SharedString::from(id))
        .test_support()
        .role(Role::Note)
        .aria_label(words)
        .into_any_element()
}
