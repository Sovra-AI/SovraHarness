//! Product palette from `SovraSRXProduction`. Raw colours stay in this module.

use gpui_kit::component::{Colorize as _, ThemeConfigColors, ThemeMode};
use gpui_kit::{Hsla, SharedString, rgb};

pub(super) const VIOLET: u32 = 0x7c_3a_ed;
pub(super) const VIOLET_DEEP: u32 = 0x6d_28_d9;
pub(super) const VIOLET_LIGHT: u32 = 0x9f_67_ff;
pub(super) const LILAC: u32 = 0xb9_8c_f0;
pub(super) const INDIGO: u32 = 0x5b_6c_f0;
// Slightly deeper than brand indigo so white control labels pass 4.5:1.
pub(super) const INDIGO_FILL: u32 = 0x55_66_e6;
pub(super) const WHITE: u32 = 0xff_ff_ff;
pub(super) const BLACK: u32 = 0x00_00_00;

#[derive(Debug, Clone, Copy)]
pub(super) struct Palette {
    pub canvas: u32,
    pub surface: u32,
    pub hover: u32,
    /// Behind navigation: the quietest tone, so the page stands forward.
    pub side: u32,
    /// Behind what Sovra itself says in an empty chat, and nothing else.
    pub speech: u32,
    pub speech_text: u32,
    pub text: u32,
    pub secondary_text: u32,
    pub muted_text: u32,
    pub link: u32,
    pub border: Hsla,
    pub control_border: u32,
    pub danger: u32,
    pub success: u32,
    pub warning: u32,
    pub status_ink: u32,
}

pub(super) fn palette(mode: ThemeMode) -> Palette {
    match mode {
        ThemeMode::Dark => Palette {
            canvas: 0x13_11_18,
            surface: 0x1e_1b_28,
            hover: 0x2a_26_38,
            side: 0x0e_0c_13,
            speech: 0x34_21_5e,
            speech_text: 0xf5_ef_ff,
            text: 0xf1_ef_f7,
            secondary_text: 0xbb_b7_cb,
            muted_text: 0xa9_a5_ba,
            link: 0xc9_a8_f7,
            border: colour(WHITE).alpha(0.12),
            // Decorative hairlines are not sufficient to identify an input.
            control_border: 0x82_7d_95,
            danger: 0xf2_66_66,
            success: 0x22_c5_5e,
            warning: 0xf5_9e_0b,
            status_ink: BLACK,
        },
        ThemeMode::Light => Palette {
            canvas: 0xfb_fa_fe,
            surface: 0xf0_ed_f9,
            hover: 0xe6_e1_f4,
            side: 0xf3_f0_fb,
            speech: 0xe4_d7_fd,
            speech_text: 0x26_13_4d,
            text: 0x21_1d_2e,
            secondary_text: 0x5b_56_6b,
            // Source 50%-alpha purple fails body-text contrast. Use opaque ink.
            muted_text: 0x62_5d_73,
            link: VIOLET_DEEP,
            border: colour(VIOLET).alpha(0.1),
            control_border: 0x7d_78_91,
            // Read as words on the tinted surface, not only on the canvas.
            danger: 0xb9_1c_1c,
            success: 0x14_6c_33,
            warning: 0x9a_43_08,
            status_ink: WHITE,
        },
    }
}

pub(super) fn colour(value: u32) -> Hsla {
    rgb(value).into()
}

fn hex(value: u32) -> SharedString {
    format!("#{value:06x}").into()
}

fn alpha(value: Hsla) -> SharedString {
    value.to_hex().into()
}

/// The tint of glass: what floats over a page, such as a menu or the message box. GPUI
/// can't blur what is behind a panel, and unblurred words are read together with the ones
/// on it. So only a trace of them comes through, and the edge and the shadow say "glass".
pub(super) fn glass(mode: ThemeMode) -> Hsla {
    colour(if mode.is_dark() {
        palette(mode).surface
    } else {
        WHITE
    })
    .alpha(0.97)
}

pub(super) fn config(mode: ThemeMode) -> ThemeConfigColors {
    let p = palette(mode);
    let active = colour(VIOLET).alpha(if mode.is_dark() { 0.24 } else { 0.10 });
    let mut config = ThemeConfigColors::default();
    config.background = Some(hex(p.canvas));
    config.foreground = Some(hex(p.text));
    config.border = Some(alpha(p.border));
    config.primary = Some(hex(VIOLET));
    config.primary_hover = Some(hex(VIOLET_DEEP));
    config.primary_active = Some(hex(VIOLET_DEEP));
    config.primary_foreground = Some(hex(WHITE));
    config.button_primary =
        Some(format!("linear-gradient(102deg, #{VIOLET:06x}, #{INDIGO_FILL:06x})").into());
    config.button_primary_hover =
        Some(format!("linear-gradient(102deg, #{VIOLET_DEEP:06x}, #{INDIGO_FILL:06x})").into());
    config.button_primary_active = Some(hex(VIOLET_DEEP));
    // A veil of the text colour, not a tone of its own: buttons stand on the page, on
    // cards and in panels, and have no outline that would tell them apart there.
    let veil = |dark: f32, light: f32| {
        alpha(colour(p.text).alpha(if mode.is_dark() { dark } else { light }))
    };
    config.button = Some(veil(0.10, 0.07));
    config.button_hover = Some(veil(0.17, 0.12));
    // The chosen one of several buttons. It has no outline or tick to tell it apart, so
    // the violet has to be seen beside the veil. A chosen row holds small text as well.
    let chosen = |dark: f32, light: f32| {
        alpha(colour(VIOLET).alpha(if mode.is_dark() { dark } else { light }))
    };
    config.button_active = Some(chosen(0.42, 0.26));
    config.button_foreground = Some(hex(p.text));
    config.secondary = Some(hex(p.hover));
    config.secondary_hover = Some(hex(p.surface));
    config.secondary_active = Some(chosen(0.34, 0.18));
    config.secondary_foreground = Some(hex(p.text));
    config.accent = Some(hex(p.hover));
    config.accent_foreground = Some(hex(p.text));
    config.muted = Some(hex(p.hover));
    config.muted_foreground = Some(hex(p.muted_text));
    config.popover = Some(alpha(glass(mode)));
    config.popover_foreground = Some(hex(p.text));
    config.accordion = Some(hex(p.surface));
    config.group_box = Some(hex(p.surface));
    config.group_box_foreground = Some(hex(p.text));
    config.group_box_title_foreground = Some(hex(p.secondary_text));
    config.input = Some(hex(p.control_border));
    config.ring = Some(hex(if mode.is_dark() {
        VIOLET_LIGHT
    } else {
        VIOLET_DEEP
    }));
    config.caret = Some(hex(p.link));
    config.link = Some(hex(p.link));
    config.link_hover = Some(hex(p.link));
    config.link_active = Some(hex(p.link));
    config.drag_border = Some(hex(p.link));
    config.drop_target = Some(alpha(active));
    config.selection = Some(alpha(active));
    config.progress_bar = Some(hex(VIOLET));
    config.slider_bar = Some(hex(VIOLET));
    config.slider_thumb = Some(hex(WHITE));
    config.skeleton = Some(hex(p.hover));
    config.switch = Some(hex(p.control_border));
    config.switch_thumb = Some(hex(WHITE));
    config.description_list_label = Some(hex(p.hover));
    config.description_list_label_foreground = Some(hex(p.secondary_text));
    config.sidebar = Some(hex(p.side));
    config.sidebar_foreground = Some(hex(p.text));
    config.sidebar_border = Some(alpha(p.border));
    config.sidebar_accent = Some(hex(p.hover));
    config.sidebar_accent_foreground = Some(hex(p.text));
    config.sidebar_primary = Some(hex(VIOLET));
    config.sidebar_primary_foreground = Some(hex(WHITE));
    config.tab = Some(hex(p.canvas));
    config.tab_foreground = Some(hex(p.secondary_text));
    config.tab_active = Some(hex(p.surface));
    config.tab_active_foreground = Some(hex(p.text));
    config.tab_bar = Some(hex(p.canvas));
    config.tab_bar_segmented = Some(hex(p.hover));
    config.scrollbar = Some(hex(p.surface));
    config.scrollbar_thumb = Some(hex(p.control_border));
    config.scrollbar_thumb_hover = Some(hex(p.link));
    config.chart_1 = Some(hex(VIOLET));
    config.chart_2 = Some(hex(INDIGO));
    config.chart_3 = Some(hex(LILAC));
    config.chart_4 = Some(hex(p.warning));
    config.chart_5 = Some(hex(p.success));
    config.chart_bullish = Some(hex(p.success));
    config.chart_bearish = Some(hex(p.danger));
    config.chart_grid = Some(alpha(p.border));
    config.overlay = Some(alpha(colour(BLACK).alpha(0.6)));
    config.window_border = Some(alpha(p.border));
    config.list = Some(hex(p.canvas));
    config.list_active = Some(alpha(active));
    config.list_active_border = Some(hex(p.link));
    config.list_even = Some(hex(p.surface));
    config.list_head = Some(hex(p.surface));
    config.list_hover = Some(hex(p.hover));
    config.table = Some(hex(p.canvas));
    config.table_active = Some(alpha(active));
    config.table_active_border = Some(hex(p.link));
    config.table_even = Some(hex(p.surface));
    config.table_head = Some(hex(p.surface));
    config.table_hover = Some(hex(p.hover));
    config.table_head_foreground = Some(hex(p.secondary_text));
    config.table_foot = Some(hex(p.surface));
    config.table_foot_foreground = Some(hex(p.secondary_text));
    config.table_row_border = Some(alpha(p.border));
    config.title_bar = Some(hex(p.side));
    config.title_bar_border = Some(alpha(p.border));
    config.status_bar = Some(hex(p.side));
    config.status_bar_border = Some(alpha(p.border));
    config.danger = Some(hex(p.danger));
    config.danger_hover = Some(hex(p.danger));
    config.danger_active = Some(hex(p.danger));
    config.danger_foreground = Some(hex(p.status_ink));
    config.success = Some(hex(p.success));
    config.success_hover = Some(hex(p.success));
    config.success_active = Some(hex(p.success));
    config.success_foreground = Some(hex(p.status_ink));
    config.warning = Some(hex(p.warning));
    config.warning_hover = Some(hex(p.warning));
    config.warning_active = Some(hex(p.warning));
    config.warning_foreground = Some(hex(p.status_ink));
    config.info = Some(hex(INDIGO_FILL));
    config.info_hover = Some(hex(INDIGO_FILL));
    config.info_active = Some(hex(INDIGO_FILL));
    config.info_foreground = Some(hex(WHITE));
    config
}
