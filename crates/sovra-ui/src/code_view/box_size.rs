//! The message box's height: drag its top edge, or focus the edge and use the arrow
//! keys. A double click lets it follow its text again. The size is kept for every
//! agent and the next time Sovra opens.

use super::*;
use gpui_kit::{MouseButton, MouseDownEvent, MouseMoveEvent, Pixels};
use sovra_core::models::ModelCommand;

/// Lines the box grows between on its own.
const AUTO_LINES: (usize, usize) = (2, 8);
/// The same in a session cut short by the terminal under it, where a second empty
/// line would push **Send** out of view, and in a box that rests as the drawing's
/// one pill, 52 high.
const SHORT_LINES: (usize, usize) = (1, 8);
/// The least and most lines it can be dragged to.
const MIN_LINES: usize = 2;
const MAX_LINES: usize = 40;
/// Lines a pane's message box on the Agents page grows between. It holds the same
/// draft as the conversation's box but never its dragged height: a pane has to keep
/// room for what its agent writes and for its buttons.
const PANE_LINES: (usize, usize) = (1, 4);
/// What the box has besides its lines, in points: its edges and the row with **Send**.
const AROUND_LINES: u16 = 96;

/// A drag in progress.
#[derive(Clone, Copy)]
pub(super) struct BoxDrag {
    from_y: Pixels,
    from_lines: usize,
    /// The most lines that leave the conversation some room.
    most: usize,
}

/// The least and most lines the box shows for a chosen height, where `fits` leave
/// **Send** in view.
pub(super) fn lines_shown(chosen: Option<u8>, short: bool, fits: usize) -> (usize, usize) {
    let auto = if short { SHORT_LINES } else { AUTO_LINES };
    let (least, most) = chosen.map_or(auto, |lines| {
        let lines = usize::from(lines).clamp(MIN_LINES, MAX_LINES);
        (lines, lines)
    });
    (least.min(fits), most.min(fits))
}

/// How many of `line` a box as tall as `most` holds above its buttons. Where not even
/// one fits, as in the smallest window at the largest text size, the whole box scrolls
/// and its text has no limit of its own: two scrolls in one another are hard to use.
fn lines_in(most: f32, line: f32) -> usize {
    let mut spare = most - design::from_points(AROUND_LINES).0 - line;
    if spare < 0. {
        return MAX_LINES;
    }
    let mut lines = 1;
    // Counted up: no float is ever turned into a count.
    while lines < MAX_LINES && line <= spare {
        spare -= line;
        lines += 1;
    }
    lines
}

impl CodeView {
    /// The height saved earlier, or chosen in another window.
    pub(super) fn load_box_lines(&mut self, cx: &mut Context<Self>) {
        let saved = self.shell.upgrade().and_then(|shell| {
            shell
                .read(cx)
                .models()
                .read(cx)
                .state
                .preferences
                .code_box_lines
        });
        if self.box_drag.is_none() && saved != self.box_lines {
            self.apply_box_lines(saved, cx);
        }
    }

    fn apply_box_lines(&mut self, lines: Option<u8>, cx: &mut Context<Self>) {
        self.box_lines = lines;
        self.box_fit = None;
        self.fit_boxes(cx);
        cx.notify();
    }

    /// The share of the session's height its message box may have. Left alone, the
    /// conversation stays more than one and a half times as tall as the box (the
    /// box stays under two fifths). Someone who dragged the box taller asked for
    /// more than that, and with the terminal open in a short window that share
    /// would hide **Send**.
    pub(super) fn box_share(&self, cx: &App) -> f32 {
        if self.box_lines.is_some() {
            0.8
        } else if self.cut_short(cx) {
            0.7
        } else {
            0.32
        }
    }

    /// The least and most lines the conversation's box shows now.
    fn session_lines(&self, cx: &App) -> (usize, usize) {
        let fits = self.session_height(cx).map_or(MAX_LINES, |height| {
            lines_in(
                design::from_points(height).0 * self.box_share(cx),
                design::tokens(cx).chat.composer_line.0,
            )
        });
        lines_shown(self.box_lines, self.cut_short(cx) || self.box_rests, fits)
    }

    /// Whether the conversation's box may rest as one pill with everything on one
    /// line: nobody dragged it taller, the terminal leaves the session its height,
    /// and the pane has the width for the gutters, the chip, the words' least
    /// room, what does the work and the round buttons. Decided from the pane the
    /// conversation was last drawn in; a pane not measured yet keeps two rows.
    pub(super) fn rests_now(&self, window: &Window, cx: &App) -> bool {
        let t = design::tokens(cx);
        let needed = gpui_kit::Rems(
            t.cockpit.gutter.0 * 2.
                + t.layout.filter_width.0 * 3.
                + t.chat.send_size.0 * 2.
                + t.cockpit.chip_height.0,
        );
        self.box_lines.is_none()
            && !self.cut_short(cx)
            && self.scroll.bounds().size.width >= needed.to_pixels(window.rem_size())
    }

    /// The least and most lines a message box shows on the page in front.
    pub(super) fn draft_lines(&self, cx: &App) -> (usize, usize) {
        match self.page {
            Page::Agents | Page::Cockpit => PANE_LINES,
            Page::Start | Page::New | Page::Git | Page::Terminal | Page::Session => {
                self.session_lines(cx)
            }
        }
    }

    /// Gives every draft the height of the page in front, when that changed: one
    /// draft is shown in its agent's pane and in its conversation.
    pub(super) fn fit_boxes(&mut self, cx: &mut Context<Self>) {
        let (least, most) = self.draft_lines(cx);
        if self.box_fit == Some((least, most)) {
            return;
        }
        self.box_fit = Some((least, most));
        for draft in self.drafts.values() {
            draft
                .input
                .update(cx, |input, cx| input.set_auto_grow(least, most, cx));
        }
    }

    fn save_box_lines(&mut self, cx: &mut Context<Self>) {
        let command = Command::Models(ModelCommand::SetCodeBoxLines {
            lines: self.box_lines,
        });
        if let Err(error) = cx.global::<RuntimeClient>().0.send(command) {
            tracing::warn!(%error, "could not save the message box size");
        }
    }

    /// Lines on show now, also for a box that still follows its text.
    fn lines_now(&self, cx: &App) -> usize {
        let (least, most) = self.session_lines(cx);
        self.active(cx)
            .and_then(|session| self.drafts.get(&session.id))
            .map_or(least, |draft| draft.input.read(cx).value().lines().count())
            .clamp(least, most)
    }

    /// The most lines the box can have while the conversation keeps a strip to read.
    fn most_lines(&self, now: usize, window: &Window, cx: &App) -> usize {
        let t = design::tokens(cx);
        let line = t.chat.composer_line.to_pixels(window.rem_size());
        let mut spare = self.scroll.bounds().size.height
            - t.layout.control_height.to_pixels(window.rem_size()) * 2.;
        let mut most = now;
        while most < MAX_LINES && line <= spare {
            spare -= line;
            most += 1;
        }
        most
    }

    fn step_box(&mut self, taller: bool, window: &Window, cx: &mut Context<Self>) {
        let now = self.lines_now(cx);
        let next = if taller {
            (now + 1).min(self.most_lines(now, window, cx))
        } else {
            now.saturating_sub(1).max(MIN_LINES)
        };
        self.apply_box_lines(u8::try_from(next).ok(), cx);
        self.save_box_lines(cx);
    }

    /// Follows the pointer while the edge is held. Called by the page, so a fast drag
    /// that leaves the thin edge keeps working.
    pub(super) fn drag_box(
        &mut self,
        event: &MouseMoveEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.box_drag else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            // Released outside the window.
            self.end_box_drag(cx);
            return;
        }
        let line = design::tokens(cx)
            .chat
            .composer_line
            .to_pixels(window.rem_size());
        let moved = ((drag.from_y - event.position.y) / line).round();
        let mut lines = drag.from_lines;
        // Whole lines, one at a time: no float is ever turned into a count.
        let mut left = moved.abs();
        for _ in 0..MAX_LINES {
            if left < 1. {
                break;
            }
            left -= 1.;
            lines = if moved > 0. {
                lines + 1
            } else {
                lines.saturating_sub(1)
            };
        }
        let lines = u8::try_from(lines.clamp(MIN_LINES, drag.most.max(MIN_LINES))).ok();
        if moved != 0. && lines != self.box_lines {
            self.apply_box_lines(lines, cx);
        }
    }

    pub(super) fn end_box_drag(&mut self, cx: &mut Context<Self>) {
        if self.box_drag.take().is_some() {
            self.save_box_lines(cx);
            cx.notify();
        }
    }

    /// The box's top edge, dragged to change its height. It straddles the border
    /// instead of taking a row of its own, so the conversation keeps that room.
    pub(super) fn box_edge(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let lines = self.lines_now(cx);
        let held = self.box_drag.is_some() || self.box_edge_focus.is_focused(window);
        h_flex()
            .id("code-composer-resize")
            .test_support()
            .track_focus(&self.box_edge_focus)
            .tab_index(0)
            .role(Role::Splitter)
            .aria_label(format!(
                "Message box height, {lines} line{}. Up and down arrows change it",
                if lines == 1 { "" } else { "s" }
            ))
            .absolute()
            .left_0()
            .right_0()
            .top(-t.space.small)
            .h(t.space.medium)
            .items_center()
            .justify_center()
            .cursor_row_resize()
            .child(
                div()
                    .w(t.layout.control_height)
                    .h(t.space.hair)
                    .rounded(t.radius.pill)
                    .bg(if held {
                        cx.theme().ring
                    } else {
                        t.material_border_strong
                    }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, event: &MouseDownEvent, window, cx| {
                    if event.click_count == 2 {
                        view.box_drag = None;
                        view.apply_box_lines(None, cx);
                        view.save_box_lines(cx);
                        return;
                    }
                    let from_lines = view.lines_now(cx);
                    view.box_drag = Some(BoxDrag {
                        from_y: event.position.y,
                        from_lines,
                        most: view.most_lines(from_lines, window, cx),
                    });
                    cx.notify();
                }),
            )
            .on_key_down(
                cx.listener(|view, event: &gpui_kit::KeyDownEvent, window, cx| {
                    match event.keystroke.key.as_str() {
                        "up" => view.step_box(true, window, cx),
                        "down" => view.step_box(false, window, cx),
                        "home" => {
                            view.apply_box_lines(None, cx);
                            view.save_box_lines(cx);
                        }
                        _ => return,
                    }
                    cx.stop_propagation();
                }),
            )
            .into_any_element()
    }
}
