//! Tokens for the workflow picture: boxes joined by lines, which a person moves
//! around, zooms and drags. Rules and reasons: `docs/styling.md` → *Workflow picture*.

use std::time::Duration;

use gpui_kit::component::ThemeMode;
use gpui_kit::{Hsla, Pixels, Rems, px};

use super::palette::{self, INDIGO, VIOLET, VIOLET_DEEP, VIOLET_LIGHT, WHITE, colour};

/// The picture's own sizes and colours. Everything else it draws with comes
/// from the theme: text, borders, the focus ring and the state colours.
///
/// The picture is laid out in grid units by `sovra_core::workflows::layout`.
/// One unit is [`Self::unit`] at zoom 1, so the whole picture follows the
/// interface scale like any other rem.
#[derive(Debug, Clone, Copy)]
pub struct WorkflowTokens {
    /// One grid unit at zoom 1. A box is 24 units by 8.
    pub unit: Rems,
    /// The height the picture takes where its pane does not give it one.
    pub height: Rems,
    /// Text in a box at zoom 1. It grows and shrinks with the zoom.
    pub text: Rems,
    /// The smallest text the picture draws, at any zoom.
    pub min_text: Rems,
    /// Below this zoom the text in a box would be smaller than `min_text`, so a
    /// box shows its number and its kind only, at `min_text`.
    pub min_readable_zoom: f32,
    pub zoom_min: f32,
    pub zoom_max: f32,
    /// How much one press of a zoom button, or one line of the wheel, zooms.
    pub zoom_step: f32,
    /// Clear space kept round the picture when it is fitted to the pane, in grid units.
    pub fit_margin: f32,
    /// Lines between boxes and the edge of a box.
    pub line: Pixels,
    /// The edge of the box the keyboard is on, of the selected box and of the
    /// drop target a step would go into.
    pub line_strong: Pixels,
    /// One dot and one space of the dotted line to an undo, at zoom 1.
    pub dash: Rems,
    /// How long an arrowhead is at zoom 1.
    pub arrow: Rems,
    /// The dot where the two columns of an **If** meet, at zoom 1.
    pub join: Rems,
    /// Corner radius of a box at zoom 1.
    pub box_radius: Rems,
    /// Space between the edge of a box and its words, at zoom 1.
    pub box_padding: Rems,
    /// Space between the lines of words in a box, at zoom 1.
    pub box_gap: Rems,
    /// An icon beside words in a box, at zoom 1.
    pub icon: Rems,
    /// The round "add a step" control. It keeps this size at every zoom, so
    /// it stays large enough to press.
    pub plus: Rems,
    /// How visible the add control is before the pointer or the keyboard reaches it.
    pub plus_idle_opacity: f32,
    /// How far the pointer moves with the button held before a press is a drag.
    pub drag_slop: Rems,
    /// The box left behind while its copy is dragged.
    pub drag_origin_opacity: f32,
    /// The length of the edge that moves along a running step, at zoom 1.
    pub running_edge: Rems,
    /// One pass of that edge along the box.
    pub running_pass: Duration,
    /// Spacing of the dots behind the picture, at zoom 1.
    pub grid_step: Rems,
    /// The dots are never drawn closer together than this.
    pub grid_min_step: Rems,
    /// Widest the words about the box the keyboard is on get.
    pub reading_width: Rems,
    /// The least height the picture keeps in the pane beside the chat. A pane
    /// too short for that and its header scrolls as one, so the picture is
    /// never squeezed to a strip.
    pub pane_picture_min_height: Rems,
    /// The least height the picture keeps while a workflow is being built: a
    /// box and a little air. The pane has nothing else to give room to then.
    pub build_picture_min_height: Rems,
    /// The widest a workflow is beside the chat. On a very wide screen the
    /// rest is the chat's.
    pub pane_max_width: Rems,
    /// How wide the step editor is where it sits beside the picture or the
    /// list.
    pub pane_editor_width: Rems,
    pub backdrop: Hsla,
    pub grid: Hsla,
    pub box_fill: Hsla,
    pub box_border: Hsla,
    /// The dashed edge around each line of the plan while there is no step yet.
    /// It is all that sets one line apart from the next.
    pub plan_border: Hsla,
    /// The lane on the right that holds what putting each step back would do.
    pub lane: Hsla,
    /// A gap a step can be dropped into.
    pub drop: Hsla,
    /// The gap the step being moved would go into.
    pub drop_active: Hsla,
    /// The moving edge of a running step.
    pub running: Hsla,
    /// How far the steps under an **If** sit in from it in the step list, for
    /// each **If** they are under.
    pub list_indent: Rems,
    /// The room a step's number takes in the step list: "12.3" at body size.
    pub list_number: Rems,
    /// The tallest a list to choose from grows in the step editor before it
    /// scrolls: the actions, and what earlier steps give back.
    pub picker_max_height: Rems,
    /// The room a number takes in the step editor: a count, a length of time.
    pub number_width: Rems,
    /// Behind the words of a blank that is still to be filled in.
    pub blank: Hsla,
    /// The edge of a blank. The icon and the words say what it is; the edge
    /// only sets it apart from the sentence.
    pub blank_border: Hsla,
}

impl WorkflowTokens {
    /// How far in a step sits in the step list when it is under `depth`
    /// **If** steps. A narrow pane halves it, so that a step five deep still
    /// has most of the pane for its words.
    #[must_use]
    pub fn list_inset(&self, depth: usize, narrow: bool) -> Rems {
        let depth = u8::try_from(depth.min(8)).map_or(8., f32::from);
        Rems(self.list_indent.0 * depth * if narrow { 0.5 } else { 1. })
    }
}

/// Authored in the 16px reference pixels of the source design, stored as rems.
fn rem(reference_px: f32) -> Rems {
    Rems(reference_px / 16.)
}

/// The amber of a blank: the accent amber every theme already uses for
/// "needs your attention".
const AMBER: u32 = 0xf5_9e_0b;

pub(super) fn build(mode: ThemeMode) -> WorkflowTokens {
    let p = palette::palette(mode);
    let dark = mode.is_dark();
    let canvas = colour(p.canvas);
    let (text, min_text) = (13., 11.);
    WorkflowTokens {
        unit: rem(14.),
        height: rem(480.),
        text: rem(text),
        min_text: rem(min_text),
        min_readable_zoom: min_text / text,
        // A box at the smallest zoom still holds its number and kind on one
        // line of `min_text`.
        zoom_min: 0.2,
        zoom_max: 2.5,
        zoom_step: 1.25,
        fit_margin: 2.,
        line: px(1.5),
        line_strong: px(2.5),
        dash: rem(4.),
        arrow: rem(9.),
        join: rem(8.),
        box_radius: rem(10.),
        box_padding: rem(6.),
        box_gap: rem(3.),
        icon: rem(14.),
        // The smallest target WCAG 2.5.8 asks for.
        plus: rem(24.),
        plus_idle_opacity: 0.6,
        drag_slop: rem(4.),
        drag_origin_opacity: 0.35,
        running_edge: rem(72.),
        running_pass: Duration::from_millis(1600),
        grid_step: rem(28.),
        grid_min_step: rem(20.),
        reading_width: rem(320.),
        pane_picture_min_height: rem(320.),
        build_picture_min_height: rem(144.),
        pane_max_width: rem(1280.),
        pane_editor_width: rem(416.),
        backdrop: if dark {
            canvas.blend(colour(INDIGO).alpha(0.07))
        } else {
            colour(0xfa_f8_ff)
        },
        grid: colour(if dark { WHITE } else { 0x4c_1d_95 }).alpha(if dark { 0.05 } else { 0.06 }),
        box_fill: colour(p.surface),
        box_border: colour(p.control_border),
        plan_border: colour(p.control_border),
        lane: colour(if dark { WHITE } else { 0x4c_1d_95 }).alpha(if dark { 0.035 } else { 0.04 }),
        drop: colour(VIOLET).alpha(if dark { 0.14 } else { 0.07 }),
        drop_active: colour(VIOLET).alpha(if dark { 0.38 } else { 0.2 }),
        running: colour(if dark { VIOLET_LIGHT } else { VIOLET_DEEP }),
        list_indent: rem(20.),
        list_number: rem(40.),
        picker_max_height: rem(260.),
        number_width: rem(96.),
        blank: colour(AMBER).alpha(if dark { 0.16 } else { 0.14 }),
        blank_border: colour(AMBER).alpha(if dark { 0.6 } else { 0.75 }),
    }
}
