//! Adaptive layout primitives: width classes, container measurement, interface
//! scale and display-aware window bounds. Rules and sources: `docs/styling.md`.

use std::rc::Rc;

use gpui_kit::component::{ActiveTheme as _, Theme, ThemeConfig};
use gpui_kit::{
    App, Bounds, Context, IntoElement, Pixels, Size, Styled as _, WeakEntity, Window, canvas, size,
};
use sovra_core::code::panes::PER_REM;
use sovra_core::models::InterfaceScale;

use super::tokens;

/// Root sizes the Sovra themes are authored at; the interface scale multiplies both.
pub(super) const BASE_FONT_SIZE: f32 = 16.;
pub(super) const BASE_MONO_FONT_SIZE: f32 = 13.;

/// Material 3 window size classes, measured in rems on the space a view actually
/// receives, so they also move when the interface scale changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum WidthClass {
    /// Below 600 reference px: one pane, side panels as overlays.
    Compact,
    /// 600–839: one primary pane, sidebar as an icon rail.
    Medium,
    /// 840–1199: sidebar plus one content pane.
    Expanded,
    /// 1200–1599: room for a docked detail or inspector pane.
    Large,
    /// 1600 and up: same panes; content stays capped and centred.
    ExtraLarge,
}

/// Windows shorter than this many rems are short for their text size: the minimum
/// window (420px) is 26 rems at 100% text but only 13 at 200%.
const SHORT_WINDOW_REMS: f32 = 20.;

/// Whether the whole window is short for its text size. Only the shell decides from
/// this; it then leaves out secondary lines such as keyboard tips, so the
/// conversation keeps room to read at large text sizes in a small window.
#[must_use]
pub fn is_short_window(window: &Window) -> bool {
    window.viewport_size().height / window.rem_size() < SHORT_WINDOW_REMS
}

/// The window's size in rems (width, height), for the shell to hand to pop-up
/// panels that must fit inside it.
#[must_use]
pub fn window_room(window: &Window) -> (f32, f32) {
    let size = window.viewport_size();
    (
        size.width / window.rem_size(),
        size.height / window.rem_size(),
    )
}

/// The largest a pop-up panel may be along one side: `cap`, or less in a window
/// with less room, leaving `reserve` for the bar it opens from and its margins.
#[must_use]
pub fn fit_within(
    window_rems: f32,
    reserve: gpui_kit::Rems,
    cap: gpui_kit::Rems,
) -> gpui_kit::Rems {
    gpui_kit::Rems((window_rems - reserve.0).clamp(0., cap.0))
}

impl WidthClass {
    /// Upper bounds in rems (16px reference) for every class but the last.
    const BOUNDS: [(f32, Self); 4] = [
        (37.5, Self::Compact),
        (52.5, Self::Medium),
        (75., Self::Expanded),
        (100., Self::Large),
    ];

    #[must_use]
    pub fn from_rems(width: f32) -> Self {
        Self::BOUNDS
            .iter()
            .find(|(bound, _)| width < *bound)
            .map_or(Self::ExtraLarge, |(_, class)| *class)
    }

    #[must_use]
    pub fn of(width: Pixels, window: &Window) -> Self {
        Self::from_rems(width / window.rem_size())
    }

    /// The whole window: only the shell's top-level panes may decide from this.
    #[must_use]
    pub fn of_window(window: &Window) -> Self {
        Self::of(window.viewport_size().width, window)
    }

    /// For the whole window: whether a side pane fits beside the sidebar and a
    /// main pane that keeps its minimum width.
    #[must_use]
    pub fn fits_side_pane(self) -> bool {
        self >= Self::Large
    }

    /// For a measured pane (sidebar already excluded): room for a detail pane
    /// (`layout.detail_width`) beside a main pane of `layout.content_min_width`.
    #[must_use]
    pub fn fits_detail_pane(self) -> bool {
        self >= Self::Expanded
    }
}

/// Measures the element it is placed in (container query) and stores the class
/// in the owning view, notifying only when the class changes. Place it as an
/// absolutely positioned child of the container: `.child(width_probe(..))`.
pub fn width_probe<V: 'static>(
    view: &Context<V>,
    class: fn(&mut V) -> &mut WidthClass,
) -> impl IntoElement + use<V> {
    pane_probe(view, class, |size, window| {
        WidthClass::of(size.width, window)
    })
}

/// How wide the element it is placed in is, in whole rems, for what lays its
/// parts out by the room there is and not by a class of width.
pub(crate) fn room_probe<V: 'static>(
    view: &Context<V>,
    room: fn(&mut V) -> &mut u16,
) -> impl IntoElement + use<V> {
    pane_probe(view, room, |size, window| whole_rems(size.width, window))
}

/// How high it is, in whole rems.
pub(crate) fn height_probe<V: 'static>(
    view: &Context<V>,
    height: fn(&mut V) -> &mut u16,
) -> impl IntoElement + use<V> {
    pane_probe(view, height, |size, window| whole_rems(size.height, window))
}

fn whole_rems(length: Pixels, window: &Window) -> u16 {
    let rems = (length / window.rem_size()).floor().clamp(0., 1_000.);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a whole number from 0 to 1000"
    )]
    let rems = rems as u16;
    rems
}

/// Tells where the element it is placed in is drawn, each time it is.
pub(crate) fn drawn_probe(drawn: impl FnOnce(Bounds<Pixels>) + 'static) -> impl IntoElement {
    canvas(move |at, _, _| drawn(at), |_, (), _, _| {})
        .absolute()
        .top_0()
        .left_0()
        .size_full()
}

/// A size in points as the page uses it, so it follows the text size.
pub fn from_points(points: u16) -> gpui_kit::Rems {
    gpui_kit::Rems(f32::from(points) / f32::from(PER_REM))
}

/// Measures the element it is placed in, like [`width_probe`], and stores the room
/// it has across and down in points, a sixteenth of a rem, so the size follows the
/// text size like everything else.
pub fn room_points_probe<V: 'static>(
    view: &Context<V>,
    room: fn(&mut V) -> &mut Option<(u16, u16)>,
) -> impl IntoElement + use<V> {
    pane_probe(view, room, |size, window| {
        let points = |length: Pixels| {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a pane is never negative, and the value is clamped first"
            )]
            let points = (length / window.rem_size() * f32::from(PER_REM))
                .floor()
                .clamp(0., f32::from(u16::MAX)) as u16;
            points
        };
        Some((points(size.width), points(size.height)))
    })
}
/// Below 30rem the history minimum (12.5rem), header, profile and spacing
/// leave too little space for several complete navigation rows.
pub(crate) fn sidebar_height_probe<V: 'static>(
    view: &Context<V>,
    short: fn(&mut V) -> &mut bool,
) -> impl IntoElement + use<V> {
    pane_probe(view, short, |size, window| {
        size.height / window.rem_size() < 30.
    })
}

/// Whether a pane is so low that its title and what it says share one line,
/// and what it shows gets the rest.
pub(crate) fn low_pane_probe<V: 'static>(
    view: &Context<V>,
    low: fn(&mut V) -> &mut bool,
) -> impl IntoElement + use<V> {
    pane_probe(view, low, |size, window| {
        size.height / window.rem_size() < 30.
    })
}

/// Whether a pane is so narrow that the buttons beside its title are signs alone, so
/// that all of it stays one row.
pub(crate) fn narrow_pane_probe<V: 'static>(
    view: &Context<V>,
    narrow: fn(&mut V) -> &mut bool,
) -> impl IntoElement + use<V> {
    pane_probe(view, narrow, |size, window| {
        size.width / window.rem_size() < 22.
    })
}

/// Whether the window has room for the sidebar, a chat at its full reading
/// width and as much again beside it. Only the shell reads the window.
pub(crate) fn has_room_beside_a_whole_chat(window: &Window, cx: &App) -> bool {
    let layout = tokens(cx).layout;
    let (width, _) = window_room(window);
    width >= layout.sidebar_width.0 + layout.reading_width.0 * 2.
}

fn pane_probe<V: 'static, T: Eq + 'static>(
    view: &Context<V>,
    class: fn(&mut V) -> &mut T,
    measure: fn(Size<Pixels>, &Window) -> T,
) -> impl IntoElement + use<V, T> {
    let view: WeakEntity<V> = view.weak_entity();
    canvas(
        move |bounds: Bounds<Pixels>, window, cx| {
            let measured = measure(bounds.size, window);
            let changed = view
                .update(cx, |view, cx| {
                    let current = class(view);
                    let changed = *current != measured;
                    if changed {
                        // Written at once so the next render reads it.
                        *current = measured;
                        cx.notify();
                    }
                    changed
                })
                .unwrap_or(false);
            if changed {
                // A notify during a draw marks the view but does not ask for
                // another frame, so after a one-step resize (maximise, a tiling
                // window manager) the page kept its old layout until something
                // else redrew the window. Ask for the frame explicitly.
                let view = view.clone();
                window.on_next_frame(move |_, cx| {
                    view.update(cx, |_, cx| cx.notify()).ok();
                });
            }
        },
        |_, (), _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// How many columns at least `min` wide fit side by side in `width` with `gap`
/// between them: never fewer than one, never more than `most`. All in rems.
#[must_use]
pub fn columns_that_fit(width: f32, min: f32, gap: f32, most: usize) -> usize {
    let most = most.max(1);
    if width.is_nan() || min <= 0. || gap < 0. {
        return 1;
    }
    (1..=most)
        .rev()
        .find(|columns| {
            // Small counts only: the cast is exact.
            #[expect(clippy::cast_precision_loss, reason = "a handful of columns")]
            let columns = *columns as f32;
            columns * min + (columns - 1.) * gap <= width
        })
        .unwrap_or(1)
}

/// What [`columns_probe`] counts: columns at least `min` wide with `gap` between
/// them, inside a container that keeps `inset` free at its two sides together,
/// and never more than `most`.
#[derive(Debug, Clone, Copy)]
pub struct ColumnFit {
    pub min: gpui_kit::Rems,
    pub gap: gpui_kit::Rems,
    pub inset: gpui_kit::Rems,
    pub most: usize,
}

/// Measures the element it is placed in, like [`width_probe`], and stores how many
/// columns fit in it (see [`columns_that_fit`]), notifying only when that number
/// changes. Place it as an absolutely positioned child of the container the
/// columns share.
pub fn columns_probe<V: 'static>(
    view: &Context<V>,
    fit: ColumnFit,
    columns: fn(&mut V) -> &mut usize,
) -> impl IntoElement + use<V> {
    let view: WeakEntity<V> = view.weak_entity();
    canvas(
        move |bounds: Bounds<Pixels>, window, cx| {
            let measured = columns_that_fit(
                bounds.size.width / window.rem_size() - fit.inset.0,
                fit.min.0,
                fit.gap.0,
                fit.most,
            );
            let changed = view
                .update(cx, |view, cx| {
                    let current = columns(view);
                    let changed = *current != measured;
                    if changed {
                        *current = measured;
                        cx.notify();
                    }
                    changed
                })
                .unwrap_or(false);
            if changed {
                // As in `width_probe`: a notify during a draw asks for no frame.
                let view = view.clone();
                window.on_next_frame(move |_, cx| {
                    view.update(cx, |_, cx| cx.notify()).ok();
                });
            }
        },
        |_, (), _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// Applies a zoom level by changing the root font size of both registered themes.
/// GPUI derives `rem` from it, so every token, text role and component scales.
pub fn set_interface_scale(scale: InterfaceScale, cx: &mut App) {
    let font_size = BASE_FONT_SIZE * scale.factor();
    let mono_font_size = BASE_MONO_FONT_SIZE * scale.factor();
    if (cx.theme().font_size.as_f32() - font_size).abs() < f32::EPSILON {
        return;
    }
    let scaled = |config: &Rc<ThemeConfig>| {
        Rc::new(ThemeConfig {
            font_size: Some(font_size),
            mono_font_size: Some(mono_font_size),
            ..(**config).clone()
        })
    };
    let mode = cx.theme().mode;
    Theme::update(cx, |theme| {
        theme.light_theme = scaled(&theme.light_theme);
        theme.dark_theme = scaled(&theme.dark_theme);
    });
    // Re-applying the mode copies the scaled config into the live theme.
    Theme::change(mode, None, cx);
}

/// Current zoom level, read back from the live theme.
#[must_use]
pub fn interface_scale(cx: &App) -> InterfaceScale {
    let percent = (cx.theme().font_size.as_f32() / BASE_FONT_SIZE * 100.).round();
    // Rounded and clamped by `from_percent`; the cast cannot lose a valid level.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "rounded, non-negative percentage well inside u16"
    )]
    InterfaceScale::from_percent(percent.clamp(0., 1000.) as u16)
}

/// First-launch window: the preferred size, never larger than 90% of the
/// display's visible area (dock/taskbar excluded), centred on it.
#[must_use]
pub fn initial_window_bounds(cx: &App) -> Bounds<Pixels> {
    let layout = tokens(cx).layout;
    let preferred = size(layout.window_width, layout.window_height);
    let fitted = cx.primary_display().map_or(preferred, |display| {
        let visible = display.visible_bounds().size;
        fit_window(
            preferred,
            size(visible.width * 0.9, visible.height * 0.9),
            size(layout.window_min_width, layout.window_min_height),
        )
    });
    Bounds::centered(None, fitted, cx)
}

/// Where a window that was at `before` opens again: there when all of it can be seen,
/// also across two displays, or else moved and shrunk into the display that shows most
/// of it. `None` when no display shows any of it.
#[must_use]
pub fn on_screen(before: Bounds<Pixels>, displays: &[Bounds<Pixels>]) -> Option<Bounds<Pixels>> {
    let area = |bounds: Bounds<Pixels>| {
        bounds.size.width.as_f32().max(0.) * bounds.size.height.as_f32().max(0.)
    };
    let seen: f32 = displays
        .iter()
        .map(|one| area(one.intersect(&before)))
        .sum();
    if seen >= area(before) - 1. {
        return Some(before);
    }
    let home = displays
        .iter()
        .filter(|one| one.intersects(&before))
        .max_by(|a, b| area(a.intersect(&before)).total_cmp(&area(b.intersect(&before))))?;
    let fitted = size(
        before.size.width.min(home.size.width),
        before.size.height.min(home.size.height),
    );
    Some(Bounds::new(
        gpui_kit::point(
            before
                .left()
                .min(home.right() - fitted.width)
                .max(home.left()),
            before
                .top()
                .min(home.bottom() - fitted.height)
                .max(home.top()),
        ),
        fitted,
    ))
}

/// Large displays get proportionally more room (up to the preferred size),
/// small ones shrink toward the minimum.
fn fit_window(preferred: Size<Pixels>, room: Size<Pixels>, min: Size<Pixels>) -> Size<Pixels> {
    size(
        preferred.width.min(room.width).max(min.width),
        preferred.height.min(room.height).max(min.height),
    )
}

#[cfg(test)]
mod tests {
    use gpui_kit::px;

    use super::*;

    #[test]
    fn pop_up_panels_shrink_to_the_room_a_window_has() {
        let cap = gpui_kit::Rems(28.75);
        let reserve = gpui_kit::Rems(4.5);
        // The minimum window at 100% text (26 rems) has less room than the cap.
        assert!((fit_within(26.25, reserve, cap).0 - 21.75).abs() < f32::EPSILON);
        // A tall window keeps the cap.
        assert!((fit_within(90., reserve, cap).0 - 28.75).abs() < f32::EPSILON);
        // Nothing negative, however small.
        assert!(fit_within(2., reserve, cap).0.abs() < f32::EPSILON);
    }

    #[test]
    fn a_window_opens_again_where_all_of_it_can_be_seen() {
        let at = |x: f32, y: f32, width: f32, height: f32| {
            Bounds::new(gpui_kit::point(px(x), px(y)), size(px(width), px(height)))
        };
        let left = at(0., 0., 1920., 1080.);
        let right = at(1920., 0., 2560., 1440.);
        let both = [left, right];
        for kept in [at(100., 80., 1280., 820.), at(1500., 100., 1000., 700.)] {
            assert_eq!(on_screen(kept, &both), Some(kept), "seen in full");
        }
        // It ran off the corner, and it was larger than the display that is left.
        assert_eq!(
            on_screen(at(1200., 600., 1280., 820.), &[left]),
            Some(at(640., 260., 1280., 820.))
        );
        assert_eq!(on_screen(at(1800., 0., 2560., 1440.), &[left]), Some(left));
        // The display it was on is gone.
        assert_eq!(on_screen(at(2400., 100., 1280., 820.), &[left]), None);
    }

    #[test]
    fn columns_are_as_many_as_fit_with_their_gaps() {
        // 25rem columns with a 1rem gap: two need 51, four need 103.
        assert_eq!(columns_that_fit(20., 25., 1., 4), 1, "never none");
        assert_eq!(columns_that_fit(50.9, 25., 1., 4), 1);
        assert_eq!(columns_that_fit(51., 25., 1., 4), 2);
        assert_eq!(columns_that_fit(102.9, 25., 1., 4), 3);
        assert_eq!(columns_that_fit(103., 25., 1., 4), 4);
        assert_eq!(columns_that_fit(500., 25., 1., 4), 4, "never past the most");
        assert_eq!(columns_that_fit(f32::NAN, 25., 1., 4), 1);
        assert_eq!(columns_that_fit(500., 0., 1., 4), 1);
    }

    #[test]
    fn width_classes_follow_material_breakpoints_in_rems() {
        assert_eq!(WidthClass::from_rems(30.), WidthClass::Compact);
        assert_eq!(WidthClass::from_rems(37.5), WidthClass::Medium);
        assert_eq!(WidthClass::from_rems(52.5), WidthClass::Expanded);
        assert_eq!(WidthClass::from_rems(75.), WidthClass::Large);
        assert_eq!(WidthClass::from_rems(100.), WidthClass::ExtraLarge);
        assert!(!WidthClass::Expanded.fits_side_pane());
        assert!(WidthClass::Large.fits_side_pane());
        assert!(!WidthClass::Medium.fits_detail_pane());
        assert!(WidthClass::Expanded.fits_detail_pane());
    }

    #[test]
    fn first_window_fits_small_displays_and_keeps_the_minimum() {
        let preferred = size(px(1280.), px(820.));
        let min = size(px(640.), px(420.));
        assert_eq!(
            fit_window(preferred, size(px(2000.), px(1200.)), min),
            preferred
        );
        assert_eq!(
            fit_window(preferred, size(px(1100.), px(700.)), min),
            size(px(1100.), px(700.))
        );
        assert_eq!(fit_window(preferred, size(px(500.), px(300.)), min), min);
    }
}
