//! Sovra's native design system. See `docs/styling.md` for provenance and usage.
//!
//! GPUI components read `cx.theme()`; app-owned surfaces use [`tokens`] and
//! [`SovraStyled`]. All raw visual values belong in this module tree.

mod chat;
mod cockpit;
pub(crate) mod library;
mod logo;
mod moments;
mod palette;
mod paragraph;
mod popup;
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
pub(crate) use workspace::{PageWidth, WEB_PAGE_BACKGROUND, browser_background, browser_theme};

use std::rc::Rc;

use gpui_kit::base::{Easing, Spring};
use gpui_kit::component::{Theme, ThemeConfig, ThemeMode, highlighter::HighlightTheme};
use gpui_kit::{App, Global};
use sovra_core::models::{ChromeKey, UiLanguage};

pub use chat::{
    ChatMeasures, OwnBubble, action_row, ask_card, ask_label, ask_why, caption, caption_lead,
    caption_line, caption_rest, caption_words, chat_frame, chat_gutters, chat_inset,
    chat_markdown_style, chat_measures, chat_prose, choice_row, compact_line, compact_row,
    emoji_mark, event_row, logo_mark, menu_panel, menu_panel_row, message_chip_button,
    message_pill_growing, own_bubble, pill_chip_slot, pill_field, pill_slot, rail, reply_body,
    reply_row, reply_row_compact, reply_row_continued, step_row, steps_header, steps_header_live,
    steps_rail,
};
pub use cockpit::{
    Avatar, AvatarSize, ChipKind, KeyOn, LineKind, Piece, RoundMark, Standing, StateMark, avatar,
    key_cap, message_chip, message_pill, program_tone, round_fill_button, round_mark, send_button,
    send_button_pressable, state_mark, status_line, status_line_asking, tone_pill,
    tone_pill_button,
};
pub use cockpit::{card_button, danger_words_button, stop_button};
pub(crate) use logo::logo;
pub use paragraph::paragraph;
pub use popup::{PopupSide, Spot, popup};
pub use responsive::{
    ColumnFit, WidthClass, columns_probe, columns_that_fit, fit_within, from_points,
    initial_window_bounds, interface_scale, is_short_window, on_screen, room_points_probe,
    set_interface_scale, width_probe, window_room,
};
pub(crate) use responsive::{
    drawn_probe, has_room_beside_a_whole_chat, height_probe, low_pane_probe, narrow_pane_probe,
    room_probe, sidebar_height_probe,
};
pub use sight::{
    Covered, Sight, follows_keyboard, group_in_sight, in_sight, label_in_sight, list_beside_others,
    list_state, mark_in_sight, row_follows_keyboard, scroll_by, scroll_by_key,
    scrolls_before_its_page, sight_probe,
};
pub(crate) use spinner::redraw_with_spinners;
pub use spinner::{spinner, status_icon, with_status_icon};
pub use styles::{
    FitsPane, ScrollEnd, Scrolls, SovraStyled, Surface, TextRole, action_button, bar_button,
    button, calm_button, markdown_style, modal_scrim, page_header, primary_button,
    quiet_icon_button, round_icon_button, scroll_edge, text_button, title_button,
};
pub(crate) use styles::{
    announced, filling_button, floating_button, menu_row, quiet_button, resting, row_line, says,
    sign, slash_pill, speech_button, text_with_slash_pills, under_switch, unseen, whole_words,
    with_soft_corners,
};
pub use tokens::{
    AccentTokens, ChatTokens, CockpitTokens, GraphTokens, LayoutTokens, MotionTokens, RadiusTokens,
    SovraTokens, SpaceTokens, StateTone, StateTones, TileTokens, TileTone, tokens,
};
pub use workflow::{BoardTokens, KindTone, KindTones, dots};
pub(crate) use workflow::{choices_in_a_row, whole_columns, whole_table};

/// "help" typed after the skills pill a few times, and then the whole word for good. The
/// `/` itself is never drawn as text.
///
/// It has to end: an empty chat may stay open all day. It begins anew when the hint does,
/// in another new chat or on coming back to an empty one. The word stands still too for a
/// person who asked for reduced motion, and while another program is in front.
#[derive(gpui_kit::IntoElement)]
pub(crate) struct TypedHelp(gpui_kit::ElementId);

impl TypedHelp {
    /// How many times it is typed at most.
    const TIMES: u32 = 3;

    pub(crate) fn new(hint: impl Into<gpui_kit::SharedString>) -> Self {
        Self(gpui_kit::ElementId::Name(hint.into()))
    }
}

impl gpui_kit::RenderOnce for TypedHelp {
    fn render(self, window: &mut gpui_kit::Window, cx: &mut App) -> impl gpui_kit::IntoElement {
        /// What shows for each tenth of the time; the word rests for the second half.
        const TYPED: [&str; 10] = [
            "▏", "h▏", "he▏", "hel▏", "help▏", "help", "help", "help", "help", "help",
        ];
        /// The first tenth that shows the finished word.
        const RESTS: u32 = 5;
        let period = tokens(cx).motion.help_hint;
        let now = cx.background_executor().now();
        let begun = *window.use_keyed_state(self.0, cx, |_, _| now).read(cx);
        if cx.reduce_motion() || period.is_zero() || !window.is_window_active() {
            return "help";
        }
        let step = moments::showing(period, 10, cx);
        // Nothing changes while the word rests, so nothing is drawn until it is over.
        let next = if step < RESTS {
            period / 10
        } else if now.duration_since(begun) >= period * (Self::TIMES - 1) {
            return "help";
        } else {
            period
        };
        moments::redraw_at_next(window.current_view(), next, cx);
        TYPED[step as usize % TYPED.len()]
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

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::Duration;

    use gpui_kit::{
        Context, IntoElement, ParentElement as _, Render, TestAppContext, VisualTestContext,
        Window, div,
    };

    use super::*;

    struct Host(Rc<Cell<usize>>);

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.0.set(self.0.get() + 1);
            div().child(TypedHelp::new("hint"))
        }
    }

    /// How often one round of the hint draws the page.
    fn draws_in_a_round(draws: &Cell<usize>, cx: &mut VisualTestContext) -> usize {
        let before = draws.get();
        for _ in 0..80 {
            cx.executor().advance_clock(Duration::from_millis(50));
            cx.run_until_parked();
        }
        draws.get() - before
    }

    fn typed_hint(cx: &mut TestAppContext) -> (Rc<Cell<usize>>, &mut VisualTestContext) {
        cx.update(gpui_kit::init);
        cx.update(init);
        let draws = Rc::new(Cell::new(0));
        let (_, cx) = cx.add_window_view({
            let draws = draws.clone();
            |_, _| Host(draws)
        });
        cx.update(|window, _| window.activate_window());
        cx.run_until_parked();
        (draws, cx)
    }

    #[gpui_kit::test]
    fn the_typed_hint_draws_only_what_changes_and_ends(cx: &mut TestAppContext) {
        let (draws, cx) = typed_hint(cx);
        // Four letters, the end of the typing, and the start of the next round.
        assert_eq!(draws_in_a_round(&draws, cx), 6);
        assert_eq!(draws_in_a_round(&draws, cx), 6);
        // The third time ends with the whole word, which stands for good.
        assert_eq!(draws_in_a_round(&draws, cx), 5);
        for _ in 0..3 {
            assert_eq!(draws_in_a_round(&draws, cx), 0);
        }
    }

    #[gpui_kit::test]
    fn the_typed_hint_rests_in_the_background(cx: &mut TestAppContext) {
        let (draws, cx) = typed_hint(cx);
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.deactivate_window();
        // What was asked for before is drawn once more, and asks for nothing.
        assert!(draws_in_a_round(&draws, cx) <= 2);
        assert_eq!(draws_in_a_round(&draws, cx), 0);
    }
}
