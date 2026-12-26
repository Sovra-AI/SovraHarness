//! The picture of a workflow that is being made, or was made just now.
//!
//! It is read, not worked on, so it is drawn at its natural size at every
//! width. Where the lists of an **If** do not fit beside each other they go
//! under each other. While Sovra's helper adds steps, the last one is marked
//! and kept in sight, and a quiet box after it says that more is coming.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    AnyElement, App, Context, FontWeight, InteractiveElement as _, IntoElement as _, MouseButton,
    ParentElement as _, Role, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
    Window, div, relative,
};
use sovra_core::workflows::{Came, FlowRect, FlowScene, FlowShape, Newest};

use super::boxes::LEADING;
use super::viewport::{FlowView, Pane, units, whole};
use super::{FlowCanvas, Frame, Looks};
use crate::design::{self, WidthClass};

/// Draws one workflow in the shape it is asked for.
pub(in crate::workflow_panel) type Drawing = Rc<dyn Fn(FlowShape) -> FlowScene>;

/// What the quiet box after the last step says.
const COMING: &str = "Sovra is adding the next step…";

/// The widest column where the pane has more room than that: a box is then a
/// little wider than usual, and never as wide as a page.
const COLUMN_AT_MOST: i32 = 36;

/// What the picture is for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::workflow_panel) enum PictureFor {
    /// To be worked on: the wide shape, which a person moves about in.
    #[default]
    Work,
    /// To be read for the first time.
    FirstLook,
    /// To watch a workflow being made.
    Building,
}

impl FlowCanvas {
    /// Shows the workflow `drawing` draws, in the shape the pane has room for.
    /// `newest` is the step the last change was about.
    pub(in crate::workflow_panel) fn set_drawing(
        &mut self,
        drawing: Drawing,
        looked_at_for: PictureFor,
        newest: Option<Newest>,
        cx: &mut Context<Self>,
    ) {
        let building = looked_at_for == PictureFor::Building;
        if building && self.looked_at_for != PictureFor::Building {
            // It starts from the top again, and follows what is added.
            self.looks = Looks::AtTheNewest;
            self.view = None;
        } else if !building && self.looks == Looks::AtTheNewest {
            self.looks = Looks::AtTheStart;
        }
        self.looked_at_for = looked_at_for;
        self.newest = newest.filter(|_| building);
        self.drawing = Some(drawing);
        let shape = self.shape_for(self.pane, self.width_class);
        self.draw_as(shape, cx);
        if let (Some(pane), None) = (self.pane, self.view) {
            self.view = Some(self.opening(pane, cx));
        }
        self.keep_newest_in_sight(cx);
    }

    /// The scene in one shape, as it is shown for what the person is doing.
    fn drawn(&self, shape: FlowShape) -> Option<FlowScene> {
        let mut scene = self.drawing.as_ref()?(shape);
        match self.looked_at_for {
            PictureFor::Work => {}
            PictureFor::FirstLook | PictureFor::Building => {
                // What can be put back is for later, and would take the room
                // of a second column.
                scene.undo_lane = None;
                scene.bounds = scene.steps_bounds;
            }
        }
        if self.looked_at_for == PictureFor::Building {
            scene = scene.with_room_for_the_next();
        }
        Some(scene)
    }

    /// The shape that fits: the lists of an **If** beside each other where
    /// there is room for them at their natural size.
    fn shape_for(&self, pane: Option<Pane>, class: WidthClass) -> FlowShape {
        let Some(pane) = pane.filter(|_| self.looked_at_for != PictureFor::Work) else {
            return FlowShape::SideBySide;
        };
        // One unit clear at each side.
        let across = whole(pane.across().floor()) - 2;
        let fits = self
            .drawn(FlowShape::SideBySide)
            .is_none_or(|scene| scene.steps_bounds.width <= across);
        if fits {
            return FlowShape::SideBySide;
        }
        FlowShape::OneColumn {
            width: if class < WidthClass::Expanded {
                across
            } else {
                across.min(COLUMN_AT_MOST)
            },
        }
    }

    fn draw_as(&mut self, shape: FlowShape, cx: &mut Context<Self>) {
        let Some(scene) = self.drawn(shape) else {
            return;
        };
        let another = self.shape != shape;
        let by_person = self.looks == Looks::WhereThePersonDid;
        let kept = (another && by_person)
            .then(|| self.first_in_sight())
            .flatten();
        self.shape = shape;
        self.take_scene(scene, cx);
        if another && !by_person && self.view.is_some() {
            self.view = self.pane.map(|pane| self.opening(pane, cx));
        }
        if let (Some((at, above)), Some(pane), Some(view)) = (kept, self.pane, self.view)
            && let Some(one) = self.scene.boxes.get(at)
        {
            // The step that was at the top is at the top again.
            let there = FlowView {
                top: units(one.rect.y) - above,
                ..view
            };
            let there = pane.centred_across(there, self.scene.steps_bounds);
            self.turn_to(pane, there, cx);
        }
    }

    /// The first box that is in sight, and how far under the top it starts.
    fn first_in_sight(&self) -> Option<(usize, f32)> {
        let view = self.view?;
        let at = self
            .scene
            .boxes
            .iter()
            .position(|one| units(one.rect.bottom()) > view.top)?;
        Some((at, units(self.scene.boxes[at].rect.y) - view.top))
    }

    /// The pane has another size: the shape that fits it now.
    pub(super) fn fit_shape(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(pane) = self.pane.filter(|_| self.drawing.is_some()) else {
            return;
        };
        let class = WidthClass::of(pane.bounds.size.width, window);
        let shape = self.shape_for(Some(pane), class);
        if shape != self.shape {
            self.draw_as(shape, cx);
        }
    }

    /// What the last change did to the step in this box.
    pub(super) fn came(&self, at: usize) -> Option<Came> {
        let newest = self.newest.as_ref()?;
        let step = self.scene.boxes.get(at)?.step.as_ref()?;
        (*step == newest.step).then_some(newest.came)
    }

    /// Where the last change was, and where the next step goes when both fit.
    fn newest_room(&self, pane: Pane, view: FlowView) -> Option<FlowRect> {
        let newest = self
            .newest
            .as_ref()
            .and_then(|newest| self.index.by_step.get(&newest.step))
            .and_then(|at| self.scene.boxes.get(*at))
            .map(|one| one.rect);
        let Some(newest) = newest else {
            // A step went, or the first one is on its way.
            return self.scene.coming;
        };
        let both = self.scene.coming.map(|coming| {
            let (x, y) = (newest.x.min(coming.x), newest.y.min(coming.y));
            FlowRect {
                x,
                y,
                width: newest.right().max(coming.right()) - x,
                height: newest.bottom().max(coming.bottom()) - y,
            }
        });
        Some(
            both.filter(|both| pane.has_room_for(view, *both))
                .unwrap_or(newest),
        )
    }

    /// Brings the newest step into sight, unless the person looks elsewhere.
    pub(super) fn keep_newest_in_sight(&mut self, cx: &mut Context<Self>) {
        if self.looks != Looks::AtTheNewest {
            return;
        }
        let (Some(pane), Some(view)) = (self.pane, self.view) else {
            return;
        };
        if let Some(room) = self.newest_room(pane, view) {
            self.turn_to(pane, pane.revealing(view, room, 1.), cx);
        }
    }

    /// "Sovra is adding the next step…", where that step will be.
    pub(super) fn coming_box(&self, frame: Frame, cx: &App) -> Option<AnyElement> {
        let room = self.scene.coming.filter(|room| frame.sees(*room))?;
        let t = design::tokens(cx);
        let w = t.workflow;
        let s = frame.s;
        let place = frame.local(room);
        Some(
            div()
                .id("workflow-flow-coming")
                .test_support()
                .role(Role::Note)
                .aria_label(COMING)
                .absolute()
                .left(place.origin.x)
                .top(place.origin.y)
                .w(place.size.width)
                .h(place.size.height)
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .gap(s.gap.max(s.hair))
                .px(s.pad)
                .rounded(s.radius)
                .border_1()
                .border_dashed()
                .border_color(cx.theme().drag_border)
                .bg(w.backdrop)
                .font_family(cx.theme().font_family.clone())
                .text_size(s.text)
                .line_height(relative(LEADING))
                .text_color(t.text_secondary)
                .child(design::status_icon(IconName::LoaderCircle, |icon| {
                    icon.size(s.icon)
                        .flex_shrink_0()
                        .text_color(t.text_secondary)
                }))
                .child(
                    div()
                        .min_w_0()
                        .whitespace_normal()
                        .font_weight(FontWeight::MEDIUM)
                        .child(COMING),
                )
                .into_any_element(),
        )
    }

    /// The way back for a person who looked elsewhere while steps are added.
    pub(super) fn back_to_the_newest(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.looked_at_for != PictureFor::Building || self.looks == Looks::AtTheNewest {
            return None;
        }
        let t = design::tokens(cx);
        Some(
            div()
                .absolute()
                .right(t.space.small)
                .bottom(t.space.small)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(design::in_sight(
                    design::button("workflow-flow-newest", "Show the newest step", cx).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.looks = Looks::AtTheNewest;
                            this.keep_newest_in_sight(cx);
                            cx.notify();
                        }),
                    ),
                ))
                .into_any_element(),
        )
    }
}
