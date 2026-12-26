//! Sovra's native design system. See `docs/styling.md` for provenance and usage.
//!
//! GPUI components read `cx.theme()`; app-owned surfaces use [`tokens`] and
//! [`SovraStyled`]. All raw visual values belong in this module tree.

mod palette;
mod paragraph;
mod responsive;
pub(crate) mod scan_code;
mod sight;
mod spinner;
mod styles;
mod tokens;
mod workflow;
mod workspace;
#[cfg(target_os = "linux")]
pub(crate) use workspace::browser_lists;
pub(crate) use workspace::{browser_background, browser_theme};

use std::rc::Rc;

use gpui_kit::base::{Easing, Spring};
use gpui_kit::component::{Theme, ThemeConfig, ThemeMode, highlighter::HighlightTheme};
use gpui_kit::{Animation, App, Global};
use sovra_core::models::{ChromeKey, UiLanguage};

pub use paragraph::paragraph;
pub use responsive::{
    ColumnFit, WidthClass, columns_probe, columns_that_fit, fit_within, initial_window_bounds,
    interface_scale, is_short_window, on_screen, set_interface_scale, width_probe, window_room,
};
pub(crate) use responsive::{has_room_beside_a_whole_chat, low_pane_probe, sidebar_height_probe};
pub use sight::{
    Covered, Sight, follows_keyboard, group_in_sight, in_sight, label_in_sight, list_beside_others,
    mark_in_sight, row_follows_keyboard, scroll_by, scroll_by_key, sight_probe,
};
pub use spinner::{spinner, status_icon, with_status_icon};
pub use styles::{
    FitsPane, SovraStyled, Surface, TextRole, bar_button, button, markdown_style, page_header,
    primary_button, round_icon_button, title_button,
};
pub(crate) use styles::{announced, slash_pill, text_with_slash_pills};
pub use tokens::{
    AccentTokens, ChatTokens, GraphTokens, LayoutTokens, MotionTokens, RadiusTokens, SovraTokens,
    SpaceTokens, TileTokens, TileTone, tokens,
};
pub use workflow::WorkflowTokens;

/// How many times the hint for a new chat types its shortcut before it stands still.
const HELP_HINT_TIMES: u8 = 3;

/// The typed letters change every 0.4 s; ten checks a second is plenty.
const HELP_HINT_FPS: f32 = 10.;

/// Types the hint's shortcut a few times, `once` long each, and then stands still.
///
/// It has to end. The hint is drawn inside `Shell::render`, so each of its pictures draws
/// the whole window again, and an empty chat may stay open all day. It begins anew when
/// the hint does: in another new chat, or on coming back to an empty one. Keep any
/// animation in a Shell-rendered function throttled and finite like this one.
pub(crate) fn help_hint_typing(once: std::time::Duration) -> Animation {
    Animation::new(once * u32::from(HELP_HINT_TIMES)).with_max_fps(HELP_HINT_FPS)
}

/// Letters typed after the skills pill at this point of [`help_hint_typing`], and the
/// whole word at its end. The `/` itself is never drawn as text.
pub(crate) fn help_hint_command(progress: f32) -> &'static str {
    let progress = if progress >= 1. {
        1.
    } else {
        (progress * f32::from(HELP_HINT_TIMES)).fract()
    };
    if progress < 0.12 {
        "▏"
    } else if progress < 0.22 {
        "h▏"
    } else if progress < 0.32 {
        "he▏"
    } else if progress < 0.42 {
        "hel▏"
    } else if progress < 0.52 {
        "help▏"
    } else {
        "help"
    }
}

struct UiLanguageState(UiLanguage);

impl Global for UiLanguageState {}

/// Current chrome/agent language. Defaults to English before preferences load.
#[must_use]
pub fn ui_language(cx: &App) -> UiLanguage {
    cx.try_global::<UiLanguageState>()
        .map_or_else(UiLanguage::default, |state| state.0.clone())
}

pub fn set_ui_language(language: UiLanguage, cx: &mut App) {
    cx.set_global(UiLanguageState(language));
}

/// Reads the current language in place. Chrome text is looked up for almost
/// every label on every frame, so the lookups must not copy the language first.
fn with_ui_language<T>(cx: &App, read: impl FnOnce(&UiLanguage) -> T) -> T {
    match cx.try_global::<UiLanguageState>() {
        Some(state) => read(&state.0),
        None => read(&UiLanguage::default()),
    }
}

#[must_use]
pub fn chrome(cx: &App, key: ChromeKey) -> &'static str {
    with_ui_language(cx, |language| sovra_core::models::chrome(language, key))
}

#[must_use]
pub fn is_rtl(cx: &App) -> bool {
    with_ui_language(cx, UiLanguage::is_rtl)
}

pub(crate) fn init(cx: &mut App) {
    cx.set_global(UiLanguageState(UiLanguage::default()));
    let config = |mode| {
        Rc::new(ThemeConfig {
            name: match mode {
                ThemeMode::Dark => "Sovra Dark".into(),
                ThemeMode::Light => "Sovra Light".into(),
            },
            mode,
            font_size: Some(responsive::BASE_FONT_SIZE),
            mono_font_size: Some(responsive::BASE_MONO_FONT_SIZE),
            // Keep GPUI's platform font resolution: SF on macOS and installed
            // native fallbacks elsewhere, without network font downloads.
            radius: Some(10),
            radius_lg: Some(18),
            shadow: Some(true),
            colors: palette::config(mode),
            // Without a mode-specific style the component keeps its light code theme,
            // which is unreadable on the dark canvas.
            highlight: Some(
                match mode {
                    ThemeMode::Dark => HighlightTheme::default_dark(),
                    ThemeMode::Light => HighlightTheme::default_light(),
                }
                .style
                .clone(),
            ),
            ..ThemeConfig::default()
        })
    };
    Theme::update(cx, |theme| {
        theme.light_theme = config(ThemeMode::Light);
        theme.dark_theme = config(ThemeMode::Dark);
    });
    Theme::change(ThemeMode::Dark, None, cx);
    let motion = tokens(cx).motion;
    Theme::update(cx, |theme| {
        theme.motion.duration_fast = motion.press;
        theme.motion.duration_normal = motion.control;
        theme.motion.duration_slow = motion.enter;
        theme.motion.easing_enter = Easing::cubic_bezier(0.23, 1., 0.32, 1.)
            .expect("the Sovra enter curve has valid control points");
        theme.motion.spring_control = Spring::new(theme.motion.duration_normal);
        theme.motion.spring_move = Spring::new(theme.motion.duration_slow);
    });
}
