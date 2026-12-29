//! The edges between the panes of the Code page: drag one to change how the page is
//! shared, or focus it and use the arrow keys. A double click goes back to the usual
//! size. The sizes are kept for every project and the next time Sovra opens; what
//! each pane gets in the window there is, is decided in `sovra_core::code::panes`.

use super::*;
use gpui_kit::{MouseButton, MouseDownEvent, MouseMoveEvent, Pixels};
use sovra_core::code::panes::{self, Pane, PaneSizes};
use sovra_core::models::ModelCommand;

/// The least the session keeps when the terminal's own least size is already
/// taller than the page, as in the smallest window at the largest text size.
/// Below this the conversation's box was laid out at no height.
const SESSION_FLOOR: u16 = 48;

pub(super) struct Columns {
    sizes: PaneSizes,
    /// The room under the top bar, in points: across and down. Unknown until the
    /// page has been drawn once.
    pub(super) room: Option<(u16, u16)>,
    /// What each pane was last given.
    shown: Vec<(Pane, u16)>,
    drag: Option<Drag>,
    focus: Vec<(Pane, gpui_kit::FocusHandle)>,
}

#[derive(Clone, Copy)]
struct Drag {
    pane: Pane,
    from: Pixels,
    size: u16,
    /// The most that leaves the middle its room.
    most: u16,
}

impl Columns {
    pub(super) fn new(cx: &mut Context<CodeView>) -> Self {
        Self {
            sizes: PaneSizes::default(),
            room: None,
            shown: Vec::new(),
            drag: None,
            focus: Pane::ALL
                .map(|pane| (pane, cx.focus_handle().tab_stop(true)))
                .to_vec(),
        }
    }

    pub(super) fn dragging(&self) -> Option<Pane> {
        self.drag.map(|drag| drag.pane)
    }

    fn shown(&self, pane: Pane) -> u16 {
        self.shown
            .iter()
            .find(|(known, _)| *known == pane)
            .map_or_else(|| self.sizes.wanted(pane), |(_, size)| *size)
    }
}

/// Up and down for the terminal, left and right for the others.
fn upright(pane: Pane) -> bool {
    pane == Pane::Terminal
}

/// Whether moving its edge right (or down) makes the pane bigger.
fn grows_forward(pane: Pane) -> bool {
    matches!(pane, Pane::Projects | Pane::Files)
}

/// How far the pointer moved, in points.
fn points(moved: Pixels, rem: Pixels) -> i32 {
    let points = (moved / rem * f32::from(panes::PER_REM)).round();
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a move across a screen is a few thousand points; the value is clamped first"
    )]
    let points = points.clamp(-100_000., 100_000.) as i32;
    points
}

impl CodeView {
    /// The sizes saved earlier, or chosen in another window.
    pub(super) fn load_columns(&mut self, cx: &mut Context<Self>) {
        let saved = self.shell.upgrade().map(|shell| {
            shell
                .read(cx)
                .models()
                .read(cx)
                .state
                .preferences
                .code_panes
        });
        if self.columns.drag.is_none()
            && let Some(saved) = saved
            && saved != self.columns.sizes
        {
            self.columns.sizes = saved;
            cx.notify();
        }
    }

    fn save_columns(&self, cx: &mut Context<Self>) {
        let command = Command::Models(ModelCommand::SetCodePanes {
            sizes: self.columns.sizes,
        });
        if let Err(error) = cx.global::<RuntimeClient>().0.send(command) {
            tracing::warn!(%error, "could not save the sizes of the panes");
        }
    }

    /// What the panes beside the main one get now.
    pub(super) fn fit_columns(&mut self, shown: &[Pane]) -> Vec<u16> {
        let across = self.columns.room.map(|(across, _)| across);
        let sizes = panes::fit(self.columns.sizes, shown, across, panes::MAIN_WIDTH);
        self.columns
            .shown
            .retain(|(pane, _)| *pane == Pane::Terminal);
        self.columns
            .shown
            .extend(shown.iter().copied().zip(sizes.iter().copied()));
        sizes
    }

    /// The height the terminal gets under the session. Never below the terminal's
    /// least size: that least size is its buttons and five rows, and a shorter box
    /// left the console's middle outside the page, where scrolling could not
    /// reach it.
    pub(super) fn fit_terminal(&mut self) -> u16 {
        let down = self.columns.room.map(|(_, down)| down);
        let size = panes::fit(
            self.columns.sizes,
            &[Pane::Terminal],
            down,
            panes::MAIN_HEIGHT,
        )[0];
        self.columns
            .shown
            .retain(|(pane, _)| *pane != Pane::Terminal);
        self.columns.shown.push((Pane::Terminal, size));
        size
    }

    /// Puts the panes side by side: the ones an edge sizes at what they get, the one
    /// in the middle with the rest.
    pub(super) fn share_row(
        &mut self,
        row: Vec<(Option<Pane>, AnyElement)>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let sides: Vec<Pane> = row.iter().filter_map(|(pane, _)| *pane).collect();
        let widths = self.fit_columns(&sides);
        let line = cx.theme().border;
        // `h_flex` centers on the cross axis, so a column only as tall as its
        // text sits in the middle and a picture taller than the page is clipped
        // off both ends. Stretch every column to the row. An explicit height,
        // once the page has been measured, is what `h_full` on those columns
        // resolves against; a bare flex grow left them at nothing in a 640×420
        // window.
        // Stretch, and stay inside the page. An explicit height taken from an
        // earlier measurement was taller than the page after the file opened, so
        // the picture was laid out below the window and clipped away.
        let mut shared = h_flex()
            .flex_1()
            .w_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .items_stretch();
        let mut before: Option<Pane> = None;
        for (index, (pane, body)) in row.into_iter().enumerate() {
            // The edge between two panes sizes the one of them that is at a side.
            let edge = before
                .filter(|before| grows_forward(*before))
                .or(pane.filter(|pane| !grows_forward(*pane)))
                .filter(|_| index > 0);
            let width = pane
                .and_then(|pane| sides.iter().position(|side| *side == pane))
                .map(|at| design::from_points(widths[at]));
            let cell = v_flex().relative().h_full().min_w_0().min_h_0();
            let cell = match width {
                Some(width) => cell.w(width).flex_shrink_0(),
                None => cell.flex_1(),
            };
            let cell = if index > 0 {
                cell.border_l_1().border_color(line)
            } else {
                cell
            };
            shared = shared.child(
                cell.child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .min_w_0()
                        .w_full()
                        .h_full()
                        .child(body),
                )
                .children(edge.map(|edge| self.column_edge(edge, window, cx))),
            );
            before = pane;
        }
        shared.into_any_element()
    }

    /// The session with its terminal under it, for a page that scrolls when it is too
    /// short for both.
    pub(super) fn with_terminal(
        &mut self,
        panes: AnyElement,
        session: &CodeSessionSummary,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> [AnyElement; 2] {
        let height = self.fit_terminal();
        let terminal = self.session_terminal(session, cx);
        // The session takes what the terminal does not. A floor of `MAIN_HEIGHT`
        // plus the terminal's least size is taller than a 420px window, which
        // pushed the terminal below the page. The terminal keeps the height
        // `fit` gave it (at least its five rows) so its box stays inside this
        // wrapper and the page can scroll that box into view.
        [
            v_flex()
                .w_full()
                .min_w_0()
                .flex_1()
                .min_h(design::from_points(SESSION_FLOOR))
                .overflow_hidden()
                .child(panes)
                .into_any_element(),
            div()
                .relative()
                .w_full()
                .min_w_0()
                .h(design::from_points(height))
                .flex_shrink_0()
                .overflow_hidden()
                .border_t_1()
                .border_color(cx.theme().border)
                .child(terminal)
                .child(self.column_edge(Pane::Terminal, window, cx))
                .into_any_element(),
        ]
    }

    /// Whether the session has the height for its name over the conversation.
    pub(super) fn room_for_heading(&self, cx: &App) -> bool {
        /// The conversation, the message box and the name, at their least.
        const ENOUGH: u16 = 304;
        self.session_height(cx)
            .is_none_or(|height| height >= ENOUGH)
    }

    /// What the terminal under it leaves the session, in points. `None` until the page
    /// has been measured.
    pub(super) fn session_height(&self, cx: &App) -> Option<u16> {
        let terminal = if self.terminal_docked(cx) {
            self.columns.shown(Pane::Terminal)
        } else {
            0
        };
        // The real remainder. Forcing `MAIN_HEIGHT` made the message box lay
        // out for a slot the page does not have, which pushed Send below it.
        self.columns
            .room
            .map(|(_, down)| down.saturating_sub(terminal))
    }

    /// Whether the terminal under the session leaves it little more than its message
    /// box, as in the smallest window.
    pub(super) fn cut_short(&self, cx: &App) -> bool {
        self.terminal_docked(cx) && !self.room_for_heading(cx)
    }

    /// The most `pane` can have now, with the other panes as they are.
    fn most_for(&self, pane: Pane) -> u16 {
        let others = self
            .columns
            .shown
            .iter()
            .filter(|(other, _)| *other != pane && upright(*other) == upright(pane))
            .map(|(_, size)| *size)
            .sum();
        let (room, main) = if upright(pane) {
            (self.columns.room.map(|(_, down)| down), panes::MAIN_HEIGHT)
        } else {
            (
                self.columns.room.map(|(across, _)| across),
                panes::MAIN_WIDTH,
            )
        };
        panes::most_now(pane, self.columns.shown(pane), room, others, main)
    }

    fn step_column(&mut self, pane: Pane, bigger: bool, cx: &mut Context<Self>) {
        let now = self.columns.shown(pane);
        let next = if bigger {
            now.saturating_add(panes::STEP).min(self.most_for(pane))
        } else {
            now.saturating_sub(panes::STEP)
        };
        self.columns.sizes.set(pane, Some(next));
        self.save_columns(cx);
        cx.notify();
    }

    /// Follows the pointer while an edge is held. Called by the page, so a fast drag
    /// that leaves the thin edge keeps working.
    pub(super) fn drag_column(
        &mut self,
        event: &MouseMoveEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.columns.drag else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            // Released outside the window.
            self.end_column_drag(cx);
            return;
        }
        let at = if upright(drag.pane) {
            event.position.y
        } else {
            event.position.x
        };
        let moved = points(at - drag.from, window.rem_size());
        let moved = if grows_forward(drag.pane) {
            moved
        } else {
            -moved
        };
        let size = (i32::from(drag.size) + moved)
            .clamp(i32::from(drag.pane.least()), i32::from(drag.most));
        let size = u16::try_from(size).ok();
        if moved != 0 && size != Some(self.columns.shown(drag.pane)) {
            self.columns.sizes.set(drag.pane, size);
            cx.notify();
        }
    }

    pub(super) fn end_column_drag(&mut self, cx: &mut Context<Self>) {
        if self.columns.drag.take().is_some() {
            self.save_columns(cx);
            cx.notify();
        }
    }

    /// The edge that sizes `pane`. It lies over the line between two panes instead of
    /// taking room of its own, and is drawn by the pane after that line, so it is on
    /// top of both.
    pub(super) fn column_edge(
        &self,
        pane: Pane,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let handle = self
            .columns
            .focus
            .iter()
            .find(|(known, _)| *known == pane)
            .map(|(_, handle)| handle.clone());
        let held = self.columns.dragging() == Some(pane)
            || handle
                .as_ref()
                .is_some_and(|handle| handle.is_focused(window));
        let grip = div().rounded(t.radius.pill).bg(if held {
            cx.theme().ring
        } else {
            t.material_border_strong
        });
        let (what, keys) = if upright(pane) {
            ("height", "Up and down")
        } else {
            ("width", "Left and right")
        };
        let edge = h_flex()
            .id(match pane {
                Pane::Projects => "code-edge-projects",
                Pane::Files => "code-edge-files",
                Pane::Chat => "code-edge-chat",
                Pane::Live => "code-edge-live",
                Pane::Terminal => "code-edge-terminal",
            })
            .test_support()
            .role(Role::Splitter)
            .aria_label(format!(
                "{} {what}, {}. {keys} arrows change it, Home goes back to the usual size",
                pane.name(),
                self.columns.shown(pane)
            ))
            .absolute()
            .items_center()
            .justify_center();
        let edge = if let Some(handle) = &handle {
            edge.track_focus(handle)
        } else {
            edge
        };
        let edge = if upright(pane) {
            edge.left_0()
                .right_0()
                .top(-t.space.compact)
                .h(t.space.small)
                .cursor_row_resize()
                .child(grip.w(t.layout.control_height).h(t.space.hair))
        } else {
            edge.top_0()
                .bottom_0()
                .left(-t.space.compact)
                .w(t.space.small)
                .cursor_col_resize()
                .child(grip.w(t.space.hair).h(t.layout.control_height))
        };
        edge.on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, event: &MouseDownEvent, _, cx| {
                // Nothing under the edge is pressed or selected with it.
                cx.stop_propagation();
                if event.click_count == 2 {
                    view.columns.drag = None;
                    view.columns.sizes.set(pane, None);
                    view.save_columns(cx);
                } else {
                    view.columns.drag = Some(Drag {
                        pane,
                        from: if upright(pane) {
                            event.position.y
                        } else {
                            event.position.x
                        },
                        size: view.columns.shown(pane),
                        most: view.most_for(pane),
                    });
                }
                cx.notify();
            }),
        )
        .on_key_down(
            cx.listener(move |view, event: &gpui_kit::KeyDownEvent, _, cx| {
                let bigger = match (event.keystroke.key.as_str(), upright(pane)) {
                    ("up", true) => true,
                    ("down", true) => false,
                    ("right", false) => grows_forward(pane),
                    ("left", false) => !grows_forward(pane),
                    ("home", _) => {
                        view.columns.sizes.set(pane, None);
                        view.save_columns(cx);
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    _ => return,
                };
                cx.stop_propagation();
                view.step_column(pane, bigger, cx);
            }),
        )
        .into_any_element()
    }
}
