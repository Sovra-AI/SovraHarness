//! The cards under each other: what starts the workflow, the line between two
//! cards with its **+**, the two paths under a card, and the empty places
//! where a step can come.
//!
//! Two paths stand side by side where there is room for a card in each, and
//! one under the other where there is not. That is decided for every fork by
//! the room it has itself.

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, Div, FontWeight, InteractiveElement as _, IntoElement as _,
    MouseButton, ParentElement as _, Role, SharedString, StatefulInteractiveElement, Styled as _,
    TestSupportExt as _, Window, div, relative,
};
use sovra_core::workflows::{Card, Fork, Hue, Lane, NO, Slot, StepState, YES};

use super::keys::Stop;
use super::{BoardView, place_key};
use crate::design::{self, BoardTokens, SovraStyled as _, TextRole};
use crate::workflow_panel::look::{self, Face, TileSize};
use crate::workflow_panel::parts::pressed_once;

/// The least room a card needs to be read beside another, in rems.
const LEAST_CARD: f32 = 15.;

/// Which piece of the line it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wire {
    /// Between two cards.
    Whole,
    /// Before an empty place.
    Short,
    /// Down to where two paths meet again, as long as the other path is.
    Rest,
    /// From where two paths met to a place with nothing after it.
    End,
}

/// Which of two paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    Yes,
    No,
}

/// Whether a fork of `room` rems has its paths side by side.
fn beside(room: f32, gap: f32) -> bool {
    (room - gap) / 2. >= LEAST_CARD
}

/// Where a **+** stands, with room for the soft ring round it while it is lit. The ring is
/// a round of its own: a shadow as wide as that has the corners of a square.
fn halo(b: &BoardTokens) -> Div {
    div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .size(b.plus_halo)
        .rounded_full()
}

impl BoardView {
    /// A card with the line that leads to it, and its paths. `followed` is
    /// whether something comes after both of them, and `room` how wide the
    /// place is, in rems.
    pub(super) fn step(
        &self,
        card: &Card,
        followed: bool,
        room: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let done = self.state_of(&card.step) == Some(StepState::Done);
        let mut parts = vec![
            self.wire(Wire::Whole, Some(&card.slot), done, cx),
            self.card(card, room, cx),
        ];
        if let Some(fork) = &card.fork {
            parts.push(self.fork(card, fork, followed, room, window, cx));
        }
        parts
    }

    /// A piece of the line, with the **+** of the place it leads through.
    fn wire(
        &self,
        wire: Wire,
        slot: Option<&Slot>,
        done: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let b = &t.board;
        let plus = slot.and_then(|slot| self.plus(slot, cx));
        let lit = slot.is_some_and(|slot| self.is_target(slot));
        div()
            .relative()
            .flex_shrink_0()
            .w(b.plus_hit)
            .map(|line| match wire {
                Wire::Whole | Wire::End => line.h(b.wire_height),
                Wire::Short => line.h(b.wire_short),
                Wire::Rest => line.flex_1().min_h(b.wire_height),
            })
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .w(b.wire)
                            .map(|line| {
                                if wire == Wire::End {
                                    line.h(b.wire_height * 0.5)
                                } else {
                                    line.h_full()
                                }
                            })
                            .bg(if lit { b.accent } else { b.wire_shade(done) }),
                    ),
            )
            .children(plus)
            .into_any_element()
    }

    /// The **+** at a place. It is drawn whenever the workflow can be changed,
    /// whatever else is open, and then it always works. While a card is moved
    /// it stands for a place the card can go to.
    fn plus(&self, slot: &Slot, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.may_change() {
            return None;
        }
        let t = design::tokens(cx);
        let b = &t.board;
        let place = place_key(slot);
        let probe = self.place_probe(slot);
        if self.is_moving() {
            if !self.is_offered(slot) {
                return None;
            }
            let lit = self.is_target(slot);
            return Some(
                div()
                    .id(SharedString::from(format!("workflow-place-{place}")))
                    .test_support()
                    .role(Role::ListBoxOption)
                    .aria_label(SharedString::from(format!(
                        "Put it {}",
                        self.board.place_words(slot)
                    )))
                    .aria_selected(lit)
                    .when(
                        lit && self.by_keys,
                        StatefulInteractiveElement::aria_active_descendant,
                    )
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(b.plus_hit)
                    .child(probe)
                    .child(
                        halo(b).when(lit, |halo| halo.bg(b.accent_glow)).child(
                            div()
                                .size(if lit { b.plus } else { t.space.medium })
                                .rounded_full()
                                .map(|dot| {
                                    if lit {
                                        dot.bg(b.accent_fill)
                                    } else {
                                        dot.bg(b.surface).border_1().border_color(b.accent)
                                    }
                                }),
                        ),
                    )
                    .into_any_element(),
            );
        }
        let open = self.open_place(cx).as_ref() == Some(slot);
        // Where two paths meet, the **+** is a stop of the arrow keys.
        let stop = Stop::Place(slot.clone());
        let on = self.cursor_shows(&stop);
        let says = if self.board.follows_a_fork(slot) {
            "Add a step after both"
        } else {
            "Add a step"
        };
        let group = SharedString::from(format!("workflow-plus-{place}"));
        let name = SharedString::from(format!("Add a step {}", self.board.place_words(slot)));
        let pressed = slot.clone();
        Some(
            div()
                .id(SharedString::from(format!("workflow-add-{place}")))
                .test_support()
                .role(Role::Button)
                .aria_label(name)
                .aria_selected(on)
                .when(on, StatefulInteractiveElement::aria_active_descendant)
                .aria_expanded(open)
                .group(group.clone())
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .size(b.plus_hit)
                .cursor_pointer()
                .when(!open, |plus| plus.tooltip(design::says(says)))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(pressed_once(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.press_place(&pressed, cx);
                })))
                .child(probe)
                .children(self.comes_into_sight(&stop, cx))
                .children(self.keyboard_mark(&stop))
                .child(
                    halo(b)
                        .id("halo")
                        .when(open || on, |halo| halo.bg(b.accent_glow))
                        .group_hover(group.clone(), |halo| halo.bg(b.accent_glow))
                        .child(
                            // Its id is what makes it and the sign in it hear of the mouse.
                            // Without one the circle filled and the sign stayed grey.
                            div()
                                .id("circle")
                                .relative()
                                .flex()
                                .items_center()
                                .justify_center()
                                .size(b.plus)
                                .rounded_full()
                                .border_1()
                                .map(|circle| {
                                    if open || on {
                                        circle
                                            .border_color(b.accent_fill)
                                            .bg(b.accent_fill)
                                            .text_color(b.action_ink)
                                    } else {
                                        circle
                                            .border_color(b.wire_ink)
                                            .bg(b.surface)
                                            .text_color(t.text_secondary)
                                    }
                                })
                                .group_hover(group.clone(), |circle| {
                                    circle
                                        .border_color(b.accent_fill)
                                        .bg(b.accent_fill)
                                        .text_color(b.action_ink)
                                })
                                .group_active(group, |circle| {
                                    circle
                                        .border_color(b.accent_deep)
                                        .bg(b.accent_deep)
                                        .text_color(b.action_ink)
                                })
                                .children(open.then(|| self.pressed.probe()))
                                .child(Icon::new(IconName::Plus).size(b.icon_small)),
                        ),
                )
                .into_any_element(),
        )
    }

    /// An empty place that says in words that a step can come there.
    fn ghost(
        &self,
        slot: &Slot,
        words: &'static str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.may_change() {
            return None;
        }
        let t = design::tokens(cx);
        let b = &t.board;
        let place = place_key(slot);
        if self.is_moving() && !self.is_offered(slot) {
            return None;
        }
        let open = self.open_place(cx).as_ref() == Some(slot);
        let lit = self.is_target(slot);
        let on = self.cursor_shows(&Stop::Place(slot.clone()));
        let (does, id) = if self.is_moving() {
            ("Put it", "workflow-place")
        } else {
            ("Add a step", "workflow-add")
        };
        let name = SharedString::from(format!("{does} {}", self.board.place_words(slot)));
        let pressed = slot.clone();
        Some(
            h_flex()
                .id(SharedString::from(format!("{id}-{place}")))
                .test_support()
                .role(Role::Button)
                .aria_label(name)
                .aria_selected(lit || on)
                .when(
                    self.by_keys && (lit || on),
                    StatefulInteractiveElement::aria_active_descendant,
                )
                .aria_expanded(open)
                .relative()
                .max_w_full()
                .items_center()
                .gap(t.space.small)
                .px(t.space.large)
                .py(t.space.small)
                .rounded(b.field_radius)
                .border_1()
                .border_dashed()
                .cursor_pointer()
                .sovra_text(TextRole::Detail, cx)
                .map(|ghost| {
                    if open || lit || on {
                        ghost
                            .border_color(b.accent)
                            .text_color(cx.theme().foreground)
                            .bg(b.accent_soft)
                    } else {
                        ghost
                            .border_color(b.wire_ink)
                            .text_color(t.text_secondary)
                            .hover(|ghost| {
                                ghost
                                    .border_color(b.accent)
                                    .text_color(cx.theme().foreground)
                                    .bg(b.accent_soft)
                            })
                    }
                })
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(pressed_once(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.press_place(&pressed, cx);
                })))
                .child(self.place_probe(slot))
                .children(open.then(|| self.pressed.probe()))
                .children(self.comes_into_sight(&Stop::Place(slot.clone()), cx))
                .children(self.keyboard_mark(&Stop::Place(slot.clone())))
                .child(Icon::new(IconName::Plus).size(b.icon_small).flex_shrink_0())
                .child(div().min_w_0().truncate().child(words))
                .into_any_element(),
        )
    }

    /// The end of the board.
    pub(super) fn last(&self, _: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let top = &self.board.top;
        let Some(end) = top.end.as_ref().filter(|_| self.may_change()) else {
            return Vec::new();
        };
        if let Some(card) = top.cards.last()
            && card.fork.is_some()
        {
            // The paths came together again, and a step can come where they did.
            let done = self.went_through(top);
            return vec![self.wire(Wire::End, Some(end), done, cx)];
        }
        let words = if top.cards.is_empty() {
            "Add the first step"
        } else {
            "Add a step"
        };
        let Some(ghost) = self.ghost(end, words, cx) else {
            return Vec::new();
        };
        vec![self.wire(Wire::Short, None, false, cx), ghost]
    }

    /// Whether a step can be added at the end of `lane`.
    pub(super) fn can_go_on(&self, lane: &Lane) -> bool {
        self.may_change() && lane.goes_on()
    }

    /// Whether the run came to the end of `lane`.
    fn went_through(&self, lane: &Lane) -> bool {
        self.way.to_the_end.contains(&lane.sequence)
    }

    /// Whether the run went into `lane`.
    fn went_into(&self, lane: &Lane) -> bool {
        self.way.taken.contains(&lane.sequence)
    }

    /// Whether the run left `lane` out.
    fn left_out(&self, lane: &Lane) -> bool {
        self.way.not_taken.contains(&lane.sequence)
    }

    // -----------------------------------------------------------------------
    // Two paths
    // -----------------------------------------------------------------------

    fn fork(
        &self,
        card: &Card,
        fork: &Fork,
        followed: bool,
        room: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let b = design::tokens(cx).board;
        let widest = if self.gave_much() {
            b.page_wide
        } else {
            b.page_width
        };
        let wide = room.min(widest.0);
        if !beside(wide, b.fork_gap.0) {
            return self.stacked(card, fork, followed, room, window, cx);
        }
        let each = (wide - b.fork_gap.0) / 2.;
        let answered = self.state_of(&card.step) == Some(StepState::Done);
        let mut side = |way: Way, lane: &Lane| {
            let faded = self.left_out(lane);
            let went = self.went_through(lane);
            v_flex()
                .relative()
                .flex_1()
                .min_w_0()
                .items_center()
                .pt(b.fork_drop)
                .when(faded, |lane| lane.opacity(b.faded))
                .child(Self::arm(way, false, self.went_into(lane), cx))
                .child(Self::sign(card, way, lane, cx))
                .children(self.lane(card, lane, followed, each, window, cx))
                .when(followed && lane.goes_on(), |side| {
                    side.pb(b.fork_corner).child(Self::arm(way, true, went, cx))
                })
        };
        let (yes, no) = (side(Way::Yes, &fork.yes), side(Way::No, &fork.no));
        v_flex()
            .id(SharedString::from(format!("workflow-fork-{}", fork.of)))
            .test_support()
            .w_full()
            .max_w(widest)
            .items_center()
            .child(div().w(b.wire).h(b.wire_fork).bg(b.wire_shade(answered)))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_stretch()
                    .gap(b.fork_gap)
                    .child(yes)
                    .child(no),
            )
            .into_any_element()
    }

    /// The piece of the line that turns into a path at its top, or out of it
    /// at its foot.
    fn arm(way: Way, foot: bool, done: bool, cx: &App) -> AnyElement {
        let b = design::tokens(cx).board;
        let half = b.fork_gap * 0.5;
        div()
            .absolute()
            .map(|arm| {
                if foot {
                    arm.bottom_0().h(b.fork_corner).border_b(b.wire)
                } else {
                    arm.top_0().h(b.fork_drop).border_t(b.wire)
                }
            })
            .border_color(b.wire_shade(done))
            .map(|arm| match (way, foot) {
                (Way::Yes, false) => arm
                    .left(relative(0.5))
                    .right(-half)
                    .ml(-b.wire_half)
                    .border_l(b.wire)
                    .rounded_tl(b.fork_corner),
                (Way::Yes, true) => arm
                    .left(relative(0.5))
                    .right(-half)
                    .ml(-b.wire_half)
                    .border_l(b.wire)
                    .rounded_bl(b.fork_corner),
                (Way::No, false) => arm
                    .right(relative(0.5))
                    .left(-half)
                    .mr(-b.wire_half)
                    .border_r(b.wire)
                    .rounded_tr(b.fork_corner),
                (Way::No, true) => arm
                    .right(relative(0.5))
                    .left(-half)
                    .mr(-b.wire_half)
                    .border_r(b.wire)
                    .rounded_br(b.fork_corner),
            })
            .into_any_element()
    }

    /// "Yes" or "No" over a path.
    fn sign(card: &Card, way: Way, lane: &Lane, cx: &App) -> AnyElement {
        let t = design::tokens(cx);
        let b = &t.board;
        let (word, key) = match way {
            Way::Yes => (YES, "yes"),
            Way::No => (NO, "no"),
        };
        div()
            .id(SharedString::from(format!(
                "workflow-path-{}-{key}",
                card.step
            )))
            .test_support()
            .role(Role::Label)
            // Where it leads, for who cannot see what stands under it.
            .aria_label(SharedString::from(format!(
                "{word}: {}",
                lane.cards
                    .first()
                    .map_or("nothing yet", |next| next.title.as_str())
            )))
            .relative()
            .flex_shrink_0()
            .px(t.space.medium)
            .py(t.space.hair)
            .rounded_full()
            .sovra_text(TextRole::Caption, cx)
            .font_weight(FontWeight::MEDIUM)
            .map(|sign| match way {
                Way::Yes => sign.bg(b.kinds.start.tile).text_color(b.kinds.start.ink),
                Way::No => sign.bg(b.hover).text_color(t.text_secondary),
            })
            .child(word)
            .into_any_element()
    }

    /// The cards of a path and its end.
    fn lane(
        &self,
        card: &Card,
        lane: &Lane,
        followed: bool,
        room: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let count = lane.cards.len();
        let mut parts: Vec<AnyElement> = Vec::with_capacity(count * 3 + 2);
        for (at, inside) in lane.cards.iter().enumerate() {
            // What comes after a fork further in comes after both of its paths.
            let followed = followed || at + 1 < count || self.can_go_on(lane);
            parts.extend(self.step(inside, followed, room, window, cx));
        }
        let Some(end) = &lane.end else {
            return parts;
        };
        if followed {
            let went = self.went_through(lane);
            // A path with nothing in it says so, and that a step can come.
            let ghost = count == 0 && !self.is_moving();
            let ghost = ghost.then(|| self.ghost(end, "Add a step", cx)).flatten();
            if let Some(ghost) = ghost {
                parts.push(self.wire(Wire::Short, None, went, cx));
                parts.push(ghost);
                parts.push(self.wire(Wire::Rest, None, went, cx));
            } else {
                parts.push(self.wire(Wire::Rest, Some(end), went, cx));
            }
            return parts;
        }
        if lane.cards.last().is_some_and(|last| last.fork.is_some()) {
            if self.may_change() {
                let went = self.went_through(lane);
                parts.push(self.wire(Wire::End, Some(end), went, cx));
            }
        } else if let Some(ghost) = self.ghost(end, "Add a step", cx) {
            parts.push(self.wire(Wire::Short, None, false, cx));
            parts.push(ghost);
        } else if lane.cards.is_empty() {
            parts.push(Self::nothing_there(card, cx));
        }
        parts
    }

    /// A path with no step in it, where none can be added.
    fn nothing_there(card: &Card, cx: &App) -> AnyElement {
        let t = design::tokens(cx);
        div()
            .id(SharedString::from(format!(
                "workflow-path-empty-{}",
                card.step
            )))
            .test_support()
            .role(Role::Note)
            .aria_label("Nothing more happens")
            .pt(t.space.small)
            .sovra_text(TextRole::Detail, cx)
            .text_color(t.text_secondary)
            .child("Nothing more happens")
            .into_any_element()
    }

    /// The two paths one under the other, on a line down their left side.
    fn stacked(
        &self,
        card: &Card,
        fork: &Fork,
        followed: bool,
        room: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let b = t.board.clone();
        let inside = (room - b.fork_indent.0).max(0.);
        let no_went = self.went_into(&fork.no);
        let met = self.went_through(&fork.yes) || self.went_through(&fork.no);
        let mut path = |way: Way, lane: &Lane| {
            let faded = self.left_out(lane);
            let goes_past = followed || way == Way::Yes;
            div()
                .relative()
                .w_full()
                .min_w_0()
                .pl(b.fork_indent)
                .pt(t.space.medium)
                // The line down to this path, and past it to the next.
                .child(
                    div()
                        .absolute()
                        .left(b.fork_rail)
                        .top_0()
                        .w(b.fork_indent - b.fork_rail)
                        .h(b.fork_elbow)
                        .border_l(b.wire)
                        .border_b(b.wire)
                        .border_color(b.wire_shade(self.went_into(lane)))
                        .rounded_bl(b.chip_radius),
                )
                .children(goes_past.then(|| {
                    div()
                        .absolute()
                        .left(b.fork_rail)
                        .top_0()
                        .bottom_0()
                        .w(b.wire)
                        .bg(b.wire_shade(if way == Way::Yes { no_went } else { met }))
                }))
                .child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .when(faded, |path| path.opacity(b.faded))
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .child(Self::sign(card, way, lane, cx)),
                        )
                        .children(self.lane(card, lane, false, inside, window, cx)),
                )
        };
        let (yes, no) = (path(Way::Yes, &fork.yes), path(Way::No, &fork.no));
        v_flex()
            .id(SharedString::from(format!("workflow-fork-{}", fork.of)))
            .test_support()
            .w_full()
            .max_w(
                if self.gave_much() {
                    b.card_wide
                } else {
                    b.card_width
                } + b.fork_indent,
            )
            .child(yes)
            .child(no)
            // The line comes back to the middle for what follows both.
            .children(followed.then(|| {
                div().relative().w_full().h(b.wire_fork).child(
                    div()
                        .absolute()
                        .left(b.fork_rail)
                        .right(relative(0.5))
                        .top_0()
                        .bottom_0()
                        .border_l(b.wire)
                        .border_b(b.wire)
                        .border_color(b.wire_shade(met))
                        .rounded_bl(b.chip_radius),
                )
            }))
            .into_any_element()
    }

    // -----------------------------------------------------------------------
    // What starts it
    // -----------------------------------------------------------------------

    pub(super) fn start(&self, _: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let b = &t.board;
        let start = &self.board.start;
        let open = self.start_is_open(cx);
        let on = self.cursor_shows(&Stop::Start);
        let words = SharedString::from(start.words.clone());
        let tile = look::tile(
            &Face::Icon(look::start_icon(start.by_hand)),
            Hue::Start,
            TileSize::Small,
            cx,
        )
        .rounded_full();
        let pill = h_flex()
            .id("workflow-start")
            .test_support()
            .role(Role::ListBoxOption)
            .aria_label(words.clone())
            .aria_selected(open || on)
            .when(on, StatefulInteractiveElement::aria_active_descendant)
            .aria_expanded(open)
            .relative()
            .max_w_full()
            .min_w_0()
            .items_center()
            .gap(t.space.small)
            .p(t.space.compact)
            .pr(t.space.medium)
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(pressed_once(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.press_start(window, cx);
            })))
            .child(tile)
            .child(
                div()
                    .min_w_0()
                    .sovra_text(TextRole::Item, cx)
                    .font_weight(if open {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .child(words),
            );
        if !open {
            return pill
                .rounded_full()
                .border_1()
                .border_color(b.line)
                .bg(b.surface)
                .shadow(if on {
                    b.ringed(b.accent, None)
                } else {
                    b.card_shadow.clone()
                })
                .hover(|pill| pill.bg(b.raise))
                .children(self.comes_into_sight(&Stop::Start, cx))
                .children(self.keyboard_mark(&Stop::Start))
                .into_any_element();
        }
        v_flex()
            .id("workflow-start-card")
            .test_support()
            .relative()
            .w_full()
            .max_w(b.card_open_width)
            .min_w_0()
            .rounded(b.card_radius)
            .bg(b.surface)
            .shadow(b.open_shadow.clone())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .children(self.comes_into_sight(&Stop::Start, cx))
            .child(Self::head_of_an_open_card(
                pill.w_full().p(t.space.small).into_any_element(),
                cx,
            ))
            .child(self.editor.clone())
            .into_any_element()
    }

    /// The first line of what is open, with the way to close it.
    pub(super) fn head_of_an_open_card(head: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .pr(t.space.compact)
            .child(div().flex_1().min_w_0().child(head))
            .child(
                design::quiet_icon_button("workflow-step-close", IconName::X, "Close", cx)
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.stop_propagation();
                        cx.emit(super::BoardEvent::Close);
                    }))
                    .map(design::in_sight),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::beside;

    #[test]
    fn two_paths_stand_side_by_side_where_each_has_room_for_a_card() {
        // The pane of the design, and the widest a fork gets.
        assert!(beside(680. / 16., 22. / 16.));
        assert!(beside(760. / 16., 22. / 16.));
        // A fork inside one of those paths, and the least window.
        assert!(!beside(330. / 16., 22. / 16.));
        assert!(!beside(400. / 16., 22. / 16.));
    }
}
