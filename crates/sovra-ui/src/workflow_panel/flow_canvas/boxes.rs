//! One box of the picture: its edge, its words at the detail its room holds,
//! its marks and what the step is doing.

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, tooltip::Tooltip, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, App, Bounds, Context, ElementId, FontWeight, Hsla,
    InteractiveElement as _, IntoElement as _, MouseButton, MouseDownEvent, ParentElement as _,
    Pixels, Rems, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, div, relative,
};
use sovra_core::workflows::{Came, FLOW_BOX_WIDTH, Mark};

use super::state::{Tone, kind_icon, mark_icon};
use super::{FlowCanvas, Mode, StepState};
use crate::design;

/// How often the edge of a running step is redrawn. It is a slow slide, and
/// every frame of it redraws the picture.
const RUNNING_FPS: f32 = 30.;
/// The height of one line of words in the picture, as a multiple of their size.
pub(super) const LEADING: f32 = 1.3;

/// How a box is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Look {
    Resting,
    /// Where a box was before it was picked up.
    LeftBehind,
    /// The copy that follows the pointer.
    Carried,
}

/// The sizes of one frame: the tokens at this zoom and text size.
#[derive(Debug, Clone, Copy)]
pub(super) struct Sizes {
    /// The zoom is below the readable minimum: words stay at the smallest
    /// readable size and a box shows as much as its room holds.
    pub(super) reduced: bool,
    /// One rem at this text size, for tokens that do not follow the zoom.
    pub(super) rem: Pixels,
    pub(super) text: Pixels,
    /// The height of one line of words.
    pub(super) line: Pixels,
    pub(super) pad: Pixels,
    pub(super) gap: Pixels,
    /// The least space kept between two things side by side.
    pub(super) hair: Pixels,
    pub(super) icon: Pixels,
    pub(super) radius: Pixels,
    pub(super) running_edge: Pixels,
    pub(super) plus: Pixels,
}

impl Sizes {
    pub(super) fn at(zoom: f32, window: &Window, cx: &App) -> Self {
        let t = design::tokens(cx);
        let w = t.workflow;
        let rem = window.rem_size();
        let scaled = |length: Rems| length.to_pixels(rem) * zoom;
        let reduced = zoom < w.min_readable_zoom;
        let smallest = w.min_text.to_pixels(rem);
        let text = if reduced {
            smallest
        } else {
            scaled(w.text).max(smallest)
        };
        Self {
            reduced,
            rem,
            text,
            line: text * LEADING,
            pad: scaled(w.box_padding),
            gap: scaled(w.box_gap),
            hair: t.space.hair.to_pixels(rem),
            icon: if reduced { smallest } else { scaled(w.icon) },
            radius: scaled(w.box_radius),
            running_edge: scaled(w.running_edge),
            plus: w.plus.to_pixels(rem),
        }
    }

    /// How many lines of words fit in `height`.
    pub(super) fn lines_in(self, height: Pixels) -> usize {
        let room = height + self.gap;
        let each = self.line + self.gap;
        if each <= Pixels::ZERO || room < each {
            return 0;
        }
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a small, positive count of lines, clamped before the cast"
        )]
        let lines = (room / each).floor().clamp(0., 64.) as usize;
        lines
    }
}

pub(super) fn tone_ink(tone: Tone, cx: &App) -> Hsla {
    let theme = cx.theme();
    match tone {
        Tone::Quiet => design::tokens(cx).text_secondary,
        Tone::Active => theme.link,
        Tone::Good => theme.success,
        Tone::Bad => theme.danger,
        Tone::Attention => theme.warning,
    }
}

fn mark_ink(mark: Mark, cx: &App) -> Hsla {
    match mark {
        Mark::CannotBeUndone => cx.theme().warning,
        Mark::LeavesThisComputer | Mark::AsksYouFirst => design::tokens(cx).text_secondary,
    }
}

impl FlowCanvas {
    /// The box at `at`, drawn at `place` in the pane.
    #[expect(
        clippy::too_many_lines,
        reason = "one box: its edge, its words at two levels of detail, its marks and its state"
    )]
    pub(super) fn step_box(
        &self,
        at: usize,
        place: Bounds<Pixels>,
        look: Look,
        s: Sizes,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let w = t.workflow;
        let one = &self.scene.boxes[at];
        let words = &self.index.words[at];
        let state = self.state_of(at);
        let selected = one.step.is_some() && one.step == self.selected;
        let on_cursor = self.cursor == Some(at) && focused && self.mode == Mode::Idle;
        let strong = selected || on_cursor || look == Look::Carried;
        let came = self.came(at);
        let described = self.described(at);
        let secondary = t.text_secondary;
        let ring = cx.theme().ring;
        let id: ElementId = match look {
            Look::Carried => "workflow-flow-dragging".into(),
            Look::Resting | Look::LeftBehind => ("workflow-flow-box", at).into(),
        };
        let tip = SharedString::from(if described.is_empty() {
            words.sentence.to_string()
        } else {
            format!("{} {described}", words.sentence)
        });

        // How much the box holds. At a readable zoom that is its sentence and
        // its marks in words; smaller, the words stay readable and there are
        // fewer of them, down to the number and the kind.
        let room = s.lines_in(place.size.height - s.pad * 2. - w.line_strong * 2.);
        let mark_rows = if s.reduced {
            0
        } else {
            // Two marks fit beside each other in a box of the usual width.
            let beside = if one.rect.width < FLOW_BOX_WIDTH {
                1
            } else {
                2
            };
            one.marks.len().div_ceil(beside).min(2)
        };
        let sentence_rows = room.saturating_sub(1 + mark_rows).min(3);

        let mut head = h_flex()
            .id(("workflow-flow-head", at))
            .test_support()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .items_center()
            .gap(s.gap.max(s.hair));
        if !s.reduced {
            head = head.child(
                Icon::new(kind_icon(one.kind))
                    .size(s.icon)
                    .flex_shrink_0()
                    .text_color(cx.theme().link),
            );
        }
        // "3 Do": the number, then the kind. The sentence under them has no
        // kind word of its own. The number is first because it is what stays
        // when a small box cuts the kind short.
        if let Some(number) = &one.number {
            head = head.child(
                div()
                    .flex_shrink_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(SharedString::from(number.clone())),
            );
        }
        head = head.child(
            div()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .child(one.kind.words()),
        );
        head = head.child(div().flex_1().min_w_0());
        // No room for the words of the marks. One icon says there is something
        // to know: the most serious mark, which sorts first. The words are in
        // the tooltip and read out.
        if s.reduced
            && let Some(mark) = one.marks.iter().min()
        {
            head = head.child(
                Icon::new(mark_icon(*mark))
                    .size(s.icon)
                    .flex_shrink_0()
                    .text_color(mark_ink(*mark, cx)),
            );
        }
        if let Some(came) = came {
            head = head.child(came_tag(at, came, s, cx));
        }
        if let Some(state) = state {
            let ink = tone_ink(state.tone(), cx);
            head = head.child(
                h_flex()
                    .id(("workflow-flow-state", at))
                    .test_support()
                    .role(Role::Label)
                    .aria_label(state.words())
                    .flex_shrink_0()
                    .items_center()
                    .gap(s.gap.max(s.hair))
                    .child(design::status_icon(state.icon(), |icon| {
                        icon.size(s.icon).flex_shrink_0().text_color(ink)
                    }))
                    .when(!s.reduced, |badge| {
                        badge.child(
                            div()
                                .flex_shrink_0()
                                .text_color(secondary)
                                .child(state.words()),
                        )
                    }),
            );
        }

        let mut element = v_flex()
            .id(id)
            .test_support()
            .role(Role::ListBoxOption)
            .aria_label(words.name.clone())
            .when(!described.is_empty(), |one| one.aria_description(described))
            .aria_selected(selected)
            .aria_position_in_set(at + 1)
            .aria_size_of_set(self.scene.boxes.len())
            .when(on_cursor && look == Look::Resting, |one| {
                one.aria_active_descendant()
            })
            .absolute()
            .left(place.origin.x)
            .top(place.origin.y)
            .w(place.size.width)
            .h(place.size.height)
            .overflow_hidden()
            .justify_center()
            .gap(s.gap)
            .px(s.pad)
            .rounded(s.radius)
            .bg(if selected {
                w.box_fill.blend(cx.theme().list_active)
            } else {
                w.box_fill
            })
            .map(|one| {
                if strong {
                    one.border_2().border_color(ring)
                } else if came.is_some() {
                    one.border_2().border_color(cx.theme().link)
                } else {
                    one.border_1().border_color(w.box_border)
                }
            })
            .font_family(cx.theme().font_family.clone())
            .text_size(s.text)
            .line_height(relative(LEADING))
            .text_color(cx.theme().foreground)
            .child(head);
        if sentence_rows > 0 {
            element = element.child(
                div()
                    .id(("workflow-flow-sentence", at))
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .flex_shrink_0()
                    .whitespace_normal()
                    .line_clamp(sentence_rows)
                    .text_ellipsis()
                    .child(words.sentence.clone()),
            );
        }
        if mark_rows > 0 && room > 1 {
            let mut marks = h_flex()
                .id(("workflow-flow-marks", at))
                .test_support()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .flex_wrap()
                .overflow_hidden()
                .max_h(s.line * 2. + s.gap)
                .gap_x(s.pad)
                .gap_y(s.gap)
                .text_color(secondary);
            for mark in &one.marks {
                marks = marks.child(
                    h_flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap(s.gap.max(s.hair))
                        .child(
                            Icon::new(mark_icon(*mark))
                                .size(s.icon)
                                .flex_shrink_0()
                                .text_color(mark_ink(*mark, cx)),
                        )
                        .child(mark.words()),
                );
            }
            element = element.child(marks);
        }
        if state == Some(StepState::Running) && look != Look::LeftBehind {
            element = element.child(running_edge(at, place.size.width, s, cx));
        }
        match look {
            Look::Carried => element
                .shadow(vec![t.elevated_shadow])
                .cursor_grabbing()
                .into_any_element(),
            Look::LeftBehind => element.opacity(w.drag_origin_opacity).into_any_element(),
            Look::Resting => element
                .cursor_pointer()
                .hover(|one| one.border_color(ring))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        // The second press of a double click means what was here
                        // at the first, such as Close on the step editor.
                        if event.click_count == 1 {
                            this.press_box(at, event.position, window, cx);
                        }
                    }),
                )
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .into_any_element(),
        }
    }
}

/// "New" on the step the last change was about, with an icon beside it. The
/// thicker edge of the box is the same sign for somebody who glances at it.
fn came_tag(at: usize, came: Came, s: Sizes, cx: &App) -> AnyElement {
    h_flex()
        .id(("workflow-flow-came", at))
        .test_support()
        .role(Role::Label)
        .aria_label(came.words())
        .flex_shrink_0()
        .items_center()
        .gap(s.gap.max(s.hair))
        .text_color(cx.theme().link)
        .child(
            Icon::new(IconName::Sparkles)
                .size(s.icon)
                .flex_shrink_0()
                .text_color(cx.theme().link),
        )
        .child(
            div()
                .flex_shrink_0()
                .font_weight(FontWeight::SEMIBOLD)
                .child(came.words()),
        )
        .into_any_element()
}

/// The edge that slides along the top of a running step. With reduced motion
/// it is a still edge the whole width: the step is running, and nothing moves.
fn running_edge(at: usize, width: Pixels, s: Sizes, cx: &App) -> AnyElement {
    let t = design::tokens(cx);
    let w = t.workflow;
    let edge = div()
        .absolute()
        .top_0()
        .left_0()
        .h(w.line_strong)
        .rounded(t.radius.pill)
        .bg(w.running);
    if cx.reduce_motion() {
        return edge.w(width).into_any_element();
    }
    let length = s.running_edge.min(width / 2.);
    let travel = width - length;
    edge.w(length)
        .with_animation(
            ("workflow-flow-running", at),
            Animation::new(w.running_pass)
                .repeat_synced()
                .with_max_fps(RUNNING_FPS),
            move |edge, turn| {
                // There and back, so the edge never jumps.
                edge.left(travel * (1. - (2. * turn - 1.).abs()))
            },
        )
        .into_any_element()
}
