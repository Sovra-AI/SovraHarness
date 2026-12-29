//! The native theme handed to packaged plugin interfaces. Views never keep a
//! second theme; each render compares this projection with what the browser saw.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, Hsla, Pixels, Window, px};

/// The colour behind a packaged page until it paints its own.
pub(crate) fn browser_background(cx: &App) -> (u8, u8, u8, u8) {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a colour channel is clamped to 0..=1 before it becomes a byte"
    )]
    let byte = |channel: f32| (channel.clamp(0., 1.) * 255.).round() as u8;
    let color = cx.theme().background.to_rgb();
    (byte(color.r), byte(color.g), byte(color.b), u8::MAX)
}

/// What an ordinary web page is drawn on when it names no colour of its own: its text
/// is black then, so Sovra's dark canvas would hide it.
pub(crate) const WEB_PAGE_BACKGROUND: (u8, u8, u8, u8) = (u8::MAX, u8::MAX, u8::MAX, u8::MAX);

/// How wide a person sees their page: as wide as there is room, or as on a smaller
/// device. In the page's own pixels, so Sovra's text size does not change it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PageWidth {
    #[default]
    Full,
    Tablet,
    Phone,
}

impl PageWidth {
    /// `None` for all the room there is.
    pub(crate) fn pixels(self) -> Option<Pixels> {
        match self {
            Self::Full => None,
            Self::Tablet => Some(px(768.)),
            Self::Phone => Some(px(390.)),
        }
    }
}

/// GTK draws a page's drop-down lists itself, in the desktop's colours and at a
/// size that ignores fractional display scales. This makes them match the page.
/// `gtk_scale` is the whole number of device pixels GTK draws per pixel.
#[cfg(target_os = "linux")]
pub(crate) fn browser_lists(window: &Window, gtk_scale: i32, cx: &App) -> String {
    let theme = cx.theme();
    // GTK's CSS has no `hsla()`, and these colours must be solid over the desktop.
    let css = |color: Hsla| {
        let color = theme.background.blend(color).to_rgb();
        format!(
            "rgb({:.0}, {:.0}, {:.0})",
            color.r * 255.,
            color.g * 255.,
            color.b * 255.
        )
    };
    let scale = f64::from(window.scale_factor()) / f64::from(gtk_scale.max(1));
    let font = f64::from(f32::from(window.rem_size())) * scale;
    let (gap, row) = (font * 0.5, font * 0.375);
    format!(
        "window, menu, treeview.view {{ background-color: {}; color: {}; font-size: {font:.0}px; }}
         menu {{ border: 1px solid {}; padding: {row:.0}px 0; }}
         menuitem {{ padding: {row:.0}px {gap:.0}px; }}
         menuitem:hover, menuitem:selected, treeview.view:selected, treeview.view:hover {{
             background-color: {}; color: {}; }}",
        css(theme.popover),
        css(theme.popover_foreground),
        css(theme.border),
        css(theme.primary),
        css(theme.primary_foreground),
    )
}

pub(crate) fn browser_theme(window: &Window, cx: &App) -> serde_json::Value {
    let theme = cx.theme();
    let css = |color: Hsla| {
        format!(
            "hsla({}deg, {}%, {}%, {})",
            color.h * 360.,
            color.s * 100.,
            color.l * 100.,
            color.a
        )
    };
    serde_json::json!({
        "font_size": f32::from(window.rem_size()),
        "pixel_ratio": window.scale_factor(),
        "dark": theme.is_dark(),
        "reduce_motion": cx.reduce_motion(),
        "colors": {
            "--sovra-background": css(theme.background),
            "--sovra-foreground": css(theme.foreground),
            "--sovra-muted": css(theme.muted),
            "--sovra-muted-foreground": css(theme.muted_foreground),
            "--sovra-border": css(theme.border),
            "--sovra-primary": css(theme.primary),
            "--sovra-primary-foreground": css(theme.primary_foreground),
            "--sovra-chart-one": css(theme.chart_1),
            "--sovra-chart-two": css(theme.chart_2),
            "--sovra-positive": css(theme.success),
            "--sovra-negative": css(theme.danger)
        }
    })
}
