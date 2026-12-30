//! Words that say what a yes is for, over the buttons that answer them.
//!
//! The buttons are always in sight. The words over them scroll when there are
//! more than the pane has room for, and then the yes waits until their end was
//! on screen, like the one of a question ([`crate::workflow_panel::questions`]).
//! In all but the smallest windows they are read at once and nothing waits.

use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, Div, FocusHandle, InteractiveElement as _, KeyDownEvent,
    ParentElement as _, Role, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, Window,
};

use super::WorkflowPane;
use crate::design::{self, Sight};
use crate::workflow_panel::parts;

/// What the hint on words that go on, and on the button that waits for them, says.
pub(super) const READ_FIRST: &str = "Read to the end first";

/// How far such words were read.
pub(super) struct ToRead {
    scroll: ScrollHandle,
    text: FocusHandle,
    seen: Option<Seen>,
}

struct Seen {
    /// The words themselves: others in their place are read anew.
    of: String,
    end: bool,
    /// They were ever more than there was room for, so the keyboard stops on them.
    long: bool,
}

impl ToRead {
    pub(super) fn new(cx: &App) -> Self {
        Self {
            scroll: ScrollHandle::new(),
            text: cx.focus_handle().tab_stop(true),
            seen: None,
        }
    }

    fn seen(&self, of: &str) -> Option<&Seen> {
        self.seen.as_ref().filter(|seen| seen.of == of)
    }

    /// Whether some of `of` has not been on screen. What was never drawn cannot have been
    /// answered either.
    pub(super) fn waits(&self, of: &str) -> bool {
        self.seen(of).is_some_and(|seen| !seen.end)
    }

    /// Takes in where the words were painted. Says whether that changes what is drawn.
    fn drawn(&mut self, of: String, sight: Sight) -> bool {
        if !sight.anything_shows() {
            return false;
        }
        let end = sight.shows_end();
        if self.seen(&of).is_none() {
            design::scroll_by(&self.scroll, -self.scroll.offset().y);
            let fits = end && sight.shows_start();
            self.seen = Some(Seen {
                of,
                end,
                long: !fits,
            });
            return !fits;
        }
        let Some(seen) = &mut self.seen else {
            return false;
        };
        let long = seen.long || !(end && sight.shows_start());
        let changes = (end && !seen.end) || long != seen.long;
        seen.end |= end;
        seen.long = long;
        changes
    }
}

impl WorkflowPane {
    /// `lines` as what is read over buttons. `of` is all they say.
    pub(super) fn read_over_buttons(
        id: &'static str,
        which: fn(&mut Self) -> &mut ToRead,
        read: &ToRead,
        of: &str,
        lines: Vec<AnyElement>,
        cx: &Context<Self>,
    ) -> Div {
        let t = design::tokens(cx);
        let ring = cx.theme().ring;
        let view = cx.weak_entity();
        let key = of.to_owned();
        let probe = design::sight_probe(move |sight, window, cx| {
            let again = view
                .update(cx, |pane, _| which(pane).drawn(key, sight))
                .unwrap_or(false);
            if again {
                // A notify while drawing marks the view and asks for no frame.
                window.on_next_frame(move |_, cx| {
                    view.update(cx, |_, cx| cx.notify()).ok();
                });
            }
        });
        let long = read.seen(of).is_some_and(|seen| seen.long);
        let area = v_flex()
            .id(id)
            .test_support()
            .role(Role::ScrollView)
            .aria_label("What to know before you answer")
            .w_full()
            .min_w_0()
            .min_h_0()
            .rounded(t.radius.button)
            .border_1()
            .border_color(cx.theme().transparent)
            .overflow_y_scroll()
            .when(long, |area| {
                area.track_focus(&read.text)
                    .focus(move |style| style.border_color(ring))
                    .on_key_down(cx.listener(move |pane, event: &KeyDownEvent, window, cx| {
                        let line = design::tokens(cx).space.medium;
                        let line = line.to_pixels(window.rem_size());
                        if !event.keystroke.modifiers.modified()
                            && design::scroll_by_key(
                                &event.keystroke.key,
                                line,
                                &which(pane).scroll,
                            )
                        {
                            cx.stop_propagation();
                            cx.notify();
                        }
                    }))
            })
            .child(
                v_flex()
                    .relative()
                    .w_full()
                    .min_w_0()
                    .flex_shrink_0()
                    .gap(t.space.small)
                    // Beside the arrow, and nothing moves when that goes.
                    .when(long, |lines| lines.pr(t.board.read_on))
                    .children(lines)
                    .child(probe),
            )
            .map(|area| design::follows_keyboard(&read.scroll, area));
        let more = read.waits(of).then(|| {
            parts::read_on(
                SharedString::from(format!("{id}-more")),
                READ_FIRST,
                cx.listener(move |pane, _, window: &mut Window, cx| {
                    let line = design::tokens(cx).space.medium;
                    let line = line.to_pixels(window.rem_size());
                    design::scroll_by_key("pagedown", line, &which(pane).scroll);
                    cx.notify();
                }),
                cx,
            )
        });
        parts::over_buttons(area, more, cx)
    }
}
