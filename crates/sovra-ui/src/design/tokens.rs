//! Typed extensions for product roles not represented by GPUI's component theme.

use std::time::Duration;

use gpui_kit::component::{ActiveTheme as _, ThemeMode};
use gpui_kit::{App, Background, BoxShadow, Hsla, Pixels, Rems, point, px};

use super::palette::{
    self, BLACK, INDIGO, LILAC, VIOLET, VIOLET_DEEP, VIOLET_LIGHT, WHITE, colour,
};

/// Native conversation roles: quiet user bubbles, readable assistant text,
/// clear composer focus and a responsive reading column.
#[derive(Debug, Clone)]
pub struct ChatTokens {
    /// Prose measure: about 80 characters of 16px reading text (WCAG 1.4.8).
    pub column_width: Rems,
    pub avatar: Rems,
    /// The live ring sits this far outside the avatar.
    pub avatar_ring_offset: Rems,
    pub row_gap: Rems,
    /// Above and below each message; two of them separate consecutive messages.
    pub message_padding: Rems,
    pub user_bubble: Background,
    pub user_bubble_foreground: Hsla,
    pub user_bubble_radius: Pixels,
    pub user_bubble_tail_radius: Pixels,
    pub user_bubble_shadow: BoxShadow,
    pub avatar_ring: Hsla,
    pub thinking_pill: Hsla,
    pub thinking_rule: Hsla,
    pub thinking_max_height: Rems,
    /// Expanded terminal output scrolls inside this height.
    pub terminal_output_max_height: Rems,
    pub composer_background: Hsla,
    pub composer_border: Hsla,
    pub composer_focus_border: Hsla,
    pub composer_focus_glow: BoxShadow,
    pub composer_radius: Pixels,
    /// One line of text in a message box, as the text control draws it.
    pub composer_line: Rems,
    pub send_size: Rems,
    pub input_wave_height: Rems,
    pub input_wave_bar_width: Rems,
    pub input_wave_bar_min_height: Rems,
    pub input_wave_gap: Rems,
    pub send_ready_background: Hsla,
    pub send_ready_foreground: Hsla,
    pub send_idle_foreground: Hsla,
    pub stop_background: Hsla,
    pub code_radius: Pixels,
    pub action_idle_opacity: f32,
    pub welcome_width: Rems,
}

/// Source accent ramp for charts/decorations. Text uses contrast-tested theme roles.
#[derive(Debug, Clone, Copy)]
pub struct AccentTokens {
    pub violet: Hsla,
    pub violet_deep: Hsla,
    pub violet_light: Hsla,
    pub lilac: Hsla,
    pub lilac_light: Hsla,
    pub indigo: Hsla,
    pub cyan: Hsla,
    pub pink: Hsla,
    pub green: Hsla,
    pub amber: Hsla,
    pub red: Hsla,
    pub sky: Hsla,
    pub slate: Hsla,
}

/// A coloured badge behind an icon or short label. Each pair is contrast-tested
/// (4.5:1) in both themes, so the foreground can carry text as well as icons.
#[derive(Debug, Clone, Copy)]
pub struct TileTone {
    pub background: Hsla,
    pub foreground: Hsla,
}

/// Badge colours for catalogue pages (Skills): a categorical palette that tells
/// groups apart, plus a neutral tone for states such as "Off" or "no results".
/// Views pick a category by position and never tint accents themselves.
#[derive(Debug, Clone, Copy)]
pub struct TileTokens {
    pub neutral: TileTone,
    pub categories: [TileTone; 6],
}

#[derive(Debug, Clone, Copy)]
pub struct SpaceTokens {
    pub hair: Rems,
    pub compact: Rems,
    pub snug: Rems,
    pub small: Rems,
    pub medium: Rems,
    pub large: Rems,
    pub extra: Rems,
    pub section: Rems,
}

#[derive(Debug, Clone, Copy)]
/// Corner radii in pixels (GPUI buttons take pixels), scaled with the root size.
pub struct RadiusTokens {
    pub small: Pixels,
    pub button: Pixels,
    pub input: Pixels,
    pub card: Pixels,
    /// Big panels and the bubble Sovra speaks in.
    pub panel: Pixels,
    pub pill: Pixels,
}

/// Geometry in rems so it follows the interface scale; see `docs/styling.md`
/// → Responsive layout. Only hairlines and OS window bounds are logical pixels.
#[derive(Debug, Clone, Copy)]
pub struct LayoutTokens {
    /// Borders and dividers stay one logical pixel at every interface scale.
    pub hairline: Pixels,
    pub catalog_row_height: Rems,
    /// The model catalog's two rows of controls plus one model row: a short window
    /// scrolls the Models page before the list gets less than this.
    pub catalog_min_height: Rems,
    pub detail_width: Rems,
    pub filter_width: Rems,
    /// Forms and settings; prose uses the narrower `chat.column_width`.
    pub reading_width: Rems,
    /// Side panes yield (undock, rail) before the main pane drops below this.
    pub content_min_width: Rems,
    pub card_min_width: Rems,
    /// Preferred width of one kanban lane (team boards, helper lanes):
    /// three fit side by side in a chat card; narrower panes wrap them into a stack.
    pub kanban_lane_width: Rems,
    /// Tallest the live team board above the chat box gets before it scrolls,
    /// so the conversation keeps most of a small window.
    pub team_dock_max_height: Rems,
    /// Voice setup and playback yield to the draft; extra controls scroll.
    pub composer_menu_width: Rems,
    /// The least the bubble Sovra speaks in has beside the bird; below it the bird
    /// stands under the bubble.
    pub speech_width: Rems,
    /// The bell's list: wide enough for a sentence, narrow like other apps' panels.
    pub notification_panel_width: Rems,
    pub notification_panel_max_height: Rems,
    /// Room a pop-up panel leaves for the bar it opens from and its margins.
    pub popover_reserve: Rems,
    /// The unread count on the bell.
    pub badge_size: Rems,
    pub composer_menu_max_height: Rems,
    pub composer_menu_compact_max_height: Rems,
    /// Tallest the guided tour card gets before it scrolls, so the page it
    /// explains stays in view even in the smallest window.
    pub tour_card_max_height: Rems,
    /// The most of the window's height an Allow card may take, so the sidebar
    /// and the page stay usable in the smallest window while it waits.
    pub approval_card_share: f32,
    /// Thickness of one segment in the tour's progress bar.
    pub tour_progress: Rems,
    /// Sleek thin progress / countdown track inside the deep-research card.
    pub research_progress_height: Rems,
    /// Circular step badge in the deep-research plan blueprint and phase stepper.
    pub research_step_badge: Rems,
    /// Compact live indicator dot for active sites viewing now.
    pub research_live_dot: Rems,
    /// Side of a QR code shown for a phone to scan; large enough for a camera at arm's length.
    pub scan_code: Rems,
    pub card_max_width: Rems,
    /// Shortest one agent's live pane gets on the Agents page; a row of panes takes
    /// the height there is above this, and the page scrolls below it.
    pub pane_min_height: Rems,
    /// Least room a pane keeps for what its agent writes, however much else it shows.
    pub pane_tail_min_height: Rems,
    /// Tallest a waiting request gets inside a pane before it scrolls there.
    pub pane_request_max_height: Rems,
    /// The same where panes stand side by side, which have more height to give.
    pub pane_request_column_max_height: Rems,
    pub dialog_width: Rems,
    pub modal_width: Rems,
    pub side_panel_width: Rems,
    /// How far beyond both edges of a list its rows are measured ([`super::list_state`]).
    pub list_measured_beyond: Rems,
    /// The chat history keeps at least this much of the sidebar (search, filters and
    /// two conversations); in a short window the page list above it scrolls instead.
    pub history_rail_min_height: Rems,
    pub command_menu_height: Rems,
    pub index_preview_height: Rems,
    pub attachment_width: Rems,
    pub attachment_preview: Rems,
    pub page_width: Rems,
    pub control_height: Rems,
    pub compact_control_height: Rems,
    pub navigation_height: Rems,
    pub icon_small: Rems,
    pub icon_medium: Rems,
    /// Square badge holding a category icon on catalogue cards.
    pub icon_tile: Rems,
    pub profile_avatar: Rems,
    pub logo_small: Rems,
    pub logo_medium: Rems,
    pub logo_hero: Rems,
    pub status_height: Rems,
    /// The name of the AI in the status line. A long one is cut, so the bell stays in sight.
    pub status_model_width: Rems,
    pub sidebar_width: Rems,
    /// The conversation beside the code editor where both fit.
    pub companion_width: Rems,
    pub history_compact_width: Rems,
    pub inspector_width: Rems,
    /// Preferred first-launch size; clamped to the display's visible area.
    pub window_width: Pixels,
    pub window_height: Pixels,
    pub window_max_width: Pixels,
    pub window_max_height: Pixels,
    pub window_min_width: Pixels,
    pub window_min_height: Pixels,
}

/// Zero durations and displacement when GPUI's reduced-motion setting is enabled.
#[derive(Debug, Clone, Copy)]
pub struct MotionTokens {
    pub enter: Duration,
    pub exit: Duration,
    pub press: Duration,
    pub control: Duration,
    pub material: Duration,
    /// One round of the typing demonstration for discovering skills in a new chat.
    pub help_hint: Duration,
    /// The bird's one hop when it says something else, and how high.
    pub hop: Duration,
    pub hop_height: Pixels,
    pub enter_distance: Pixels,
}

/// The knowledge map: an interactive force-directed picture of saved links.
/// Link colours are a categorical set distinct in both themes; meaning is never
/// carried by colour alone (each link kind is also named in the legend and labels).
#[derive(Debug, Clone, Copy)]
pub struct GraphTokens {
    pub height: Rems,
    /// Shorter drawing for compact panes, so the words below stay within reach.
    pub compact_height: Rems,
    /// Swimlane of past and upcoming runs on the Schedules page.
    pub timeline_height: Rems,
    pub timeline_compact_height: Rems,
    pub timeline_lane: Rems,
    pub timeline_dot: Rems,
    pub timeline_label_width: Rems,
    /// A detail nobody links to; well-linked details grow towards `node_max`.
    pub node: Rems,
    pub node_max: Rems,
    pub chat_node: Rems,
    /// Every node is at least this large to point at, whatever its drawn size.
    pub hit: Rems,
    pub link_marker: Rems,
    pub label_width: Rems,
    pub focused_label_width: Rems,
    pub legend_swatch: Rems,
    pub line: Pixels,
    pub line_focus: Pixels,
    pub ring: Pixels,
    /// Opacity of everything outside the hovered or selected neighbourhood.
    pub faded: f32,
    pub zoom_min: f32,
    pub zoom_max: f32,
    pub zoom_step: f32,
    /// Zoom at which every detail shows its words, not only hubs and the focus.
    pub zoom_labels: f32,
    pub backdrop: Hsla,
    pub grid: Hsla,
    pub detail: Hsla,
    pub chat: Hsla,
    pub focus: Hsla,
    pub halo: Hsla,
    pub label: Hsla,
    pub subject: Hsla,
    pub message: Hsla,
    pub version: Hsla,
    pub saved_from: Hsla,
}

/// The Training page: a live chart of learning, the numbers beside it and the
/// expert settings. Sizes follow the interface scale like every other token.
#[derive(Debug, Clone, Copy)]
pub struct TrainingTokens {
    /// The loss chart keeps this height so the lines stay readable while the
    /// pane's width changes.
    pub chart_height: Rems,
    /// A shorter chart for compact panes, so the numbers below stay in reach.
    pub chart_compact_height: Rems,
    /// Preferred width of one number tile; a row wraps when tiles no longer fit.
    pub tile_width: Rems,
    /// Width of one expert number field with its plus and minus buttons.
    pub field_width: Rems,
    /// Tallest the written sample and a tried model's answer get before they scroll.
    pub sample_max_height: Rems,
    /// Line marking a chart series in its legend.
    pub legend_mark: Rems,
    pub legend_mark_height: Rems,
}

/// Interactive OpenStreetMap place cards inside chat replies.
#[derive(Debug, Clone, Copy)]
pub struct MapTokens {
    pub width: Rems,
    pub height: Rems,
    pub pin_size: Rems,
    pub pin_half: Rems,
    pub pin_bg: Hsla,
    pub pin_fg: Hsla,
    pub pin_selected_bg: Hsla,
    pub pin_selected_fg: Hsla,
    pub pin_ring: Hsla,
    pub overlay_bg: Hsla,
    pub overlay_fg: Hsla,
}

/// Code tab change cards: added and removed lines read in both themes without
/// relying on colour alone (each line also keeps its `+`/`−` marker).
#[derive(Debug, Clone, Copy)]
pub struct DiffTokens {
    pub added_background: Hsla,
    pub removed_background: Hsla,
    pub added_text: Hsla,
    pub removed_text: Hsla,
    /// Tallest a change card or command output gets before it scrolls.
    pub max_height: Rems,
    /// Tallest a drawing (an SVG file) is shown; wider ones scale down.
    pub drawing_max_height: Rems,
    /// Width of the compact mode and model pickers in the composer.
    pub picker_width: Rems,
}

/// How a session stands on the Cockpit, in three colours: the strong one of its
/// ring, its badge and the edge of its card, and a ground with the ink that is read
/// on it for pills, the key file and lettered tiles. Each ink is at 4.5:1 or better
/// on its ground in both themes. A shape always says the same as the colour.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StateTone {
    pub line: Hsla,
    pub ground: Hsla,
    pub ink: Hsla,
}

/// One [`StateTone`] for each way a session stands. A failing check looks as
/// stuck does.
#[derive(Debug, Clone, Copy)]
pub struct StateTones {
    pub needs: StateTone,
    pub stuck: StateTone,
    pub ready: StateTone,
    pub working: StateTone,
    pub idle: StateTone,
}

/// Code's Cockpit: the row of sessions over the one that needs the person. The
/// sizes are the chosen drawing's, in its reference pixels; `docs/styling.md` →
/// Cockpit pieces says which line of the drawing each comes from.
#[derive(Debug, Clone, Copy)]
pub struct CockpitTokens {
    /// What is read on the page, in one column: the band, the card, the lines,
    /// the conversation and the message box share it.
    pub column_width: Rems,
    /// Beside that column, on both sides.
    pub gutter: Rems,
    /// Above and below the band of the session in front; between the hints of the
    /// key bar.
    pub band_pad: Rems,
    /// The row with the project's name over the seats.
    pub title_height: Rems,
    /// The presence bar. It grows with the text size; this is its least.
    pub presence_height: Rems,
    /// The widest a seat of the presence bar gets. Seats share the bar evenly
    /// up to this and stand at its start, as the drawing has them: one or two
    /// sessions are one or two seats, never a tab as wide as the bar.
    pub seat_width: Rems,
    /// The least a seat with its words takes; past that the row scrolls sideways.
    pub seat_min_width: Rems,
    /// The round mark of a seat, with the program's letters in it.
    pub ring: Rems,
    /// The same in a row of the calm screen.
    pub ring_calm: Rems,
    /// The same mark on the session in front.
    pub ring_front: Rems,
    /// A program's letters before one line of the conversation. Beside a whole
    /// reply they are `chat.avatar`.
    pub avatar_small: Rems,
    /// The column of the words "Goal" and "You last said" before what they name.
    pub label_width: Rems,
    /// The name of a session's place in a row of the calm screen.
    pub calm_name_width: Rems,
    /// How solid the answers of the card are while a press would not count yet:
    /// the moment after the screen moved to another session.
    pub unarmed_opacity: f32,
    /// How solid the words of a seat are when its session is idle.
    pub idle_opacity: f32,
    /// The rail of files and changes beside the card, on a large page.
    pub rail_width: Rems,
    /// The same where the page has just room enough to keep it beside the card.
    pub rail_width_narrow: Rems,
    /// Inside the rail, to its sides; between the round mark and the heading of
    /// the calm screen.
    pub rail_pad: Rems,
    /// The round mark over the screen that has no session in front.
    pub calm_mark: Rems,
    /// The tick or the grid in that mark.
    pub calm_sign: Rems,
    /// The least the conversation keeps where the page is one scroll and it is
    /// as tall as its rows, and the least the list of the calm screen keeps.
    pub talk_min_height: Rems,
    /// The least the conversation keeps where it scrolls in a room of its own:
    /// a few rows. It takes all the room left under the card, and only a page
    /// with less than this left for it scrolls as a whole.
    pub talk_floor: Rems,
    /// The widest the person's own message gets in the conversation.
    pub bubble_width: Rems,
    /// One line of another session in the conversation.
    pub talk_row: Rems,
    /// The line that opens a run of steps in the conversation.
    pub fold_height: Rems,
    /// One choice of the switch between every session and the one in front.
    pub switch_height: Rems,
    /// A state pill and a count chip.
    pub pill_height: Rems,
    /// The chip in the message box that says who the message is for.
    pub chip_height: Rems,
    pub chip_max_width: Rems,
    /// The least the message box is high: one line of words in the glass pill.
    pub box_min_height: Rems,
    /// The shape before the words of a pill: a dot, a triangle, a tick.
    pub mark: Rems,
    /// The round tinted mark before a status line, and before a check.
    pub line_mark: Rems,
    /// A key cap: as high, and at least as wide.
    pub key_cap: Rems,
    /// The round button that puts a status line away.
    pub dismiss: Rems,
    /// The round previous and next buttons of the band.
    pub turn_button: Rems,
    /// The coloured start edge of the card and of a line about a session.
    pub edge: Rems,
    /// Between the parts of a row: a label and its words, a mark and its sentence.
    pub gap: Rems,
    /// Between the rows of the conversation, and inside one hint of the key bar.
    pub gap_small: Rems,
    /// Inside the card and a choice; between a program's letters and a reply.
    pub inset: Rems,
    /// Above and below a file row and the words of a status line.
    pub inset_row: Rems,
    /// Around a seat and between its mark and its words.
    pub inset_seat: Rems,
    /// Between the rows of the decision card.
    pub card_gap: Rems,
    /// Inside the decision card, at its end side.
    pub card_pad_end: Rems,
    /// Between the goal and the line under it in the band.
    pub fact_gap: Rems,
    /// The lettered tile of a choice on the card.
    pub tile: Rems,
    /// Inside the place chip of the band, to its sides.
    pub chip_pad: Rems,
    /// The letters in a program's mark, as a share of the mark's size.
    pub monogram_share: f32,
    /// How far in from the ring the disc with the letters starts, as a share.
    pub monogram_inset: f32,
    /// The thickness of the ring, as a share of the mark's size.
    pub ring_share: f32,
    pub key_radius: Pixels,
    /// A place chip and a lettered tile.
    pub chip_radius: Pixels,
    /// A status line, the tab of the seat in front and a file row.
    pub line_radius: Pixels,
    /// A choice, and a row of the calm screen.
    pub row_radius: Pixels,
    pub tones: StateTones,
    /// The sign in a solid badge, on every state's strong colour.
    pub badge_ink: Hsla,
    /// Behind a key cap in a plain button, and in the filled one.
    pub key_ground: Hsla,
    pub key_ground_primary: Hsla,
    pub key_opacity: f32,
    /// The dashed edge of a line that still waits, and of the calm mark on
    /// **All sessions**: the edge of a control, which is seen on every ground.
    pub control_edge: Hsla,
}

impl SovraTokens {
    /// The colour a terminal program asked for: `None` for the pane's own. The
    /// sixteen named colours are this theme's; the rest are the program's choice.
    pub fn terminal_colour(&self, colour: sovra_core::code::console::ConsoleColor) -> Option<Hsla> {
        use sovra_core::code::console::ConsoleColor;
        match colour {
            ConsoleColor::Default => None,
            ConsoleColor::Indexed(index @ 0..=15) => Some(self.terminal[usize::from(index)]),
            ConsoleColor::Indexed(_) | ConsoleColor::Rgb(..) => {
                let (red, green, blue) = colour.rgb()?;
                Some(gpui_kit::rgb(u32::from_be_bytes([0, red, green, blue])).into())
            }
        }
    }
}

/// Inline chat media cards and the full-screen preview overlay.
#[derive(Debug, Clone, Copy)]
pub struct MediaTokens {
    pub card_max_width: Rems,
    pub inline_image_max_height: Rems,
    pub inline_preview_max_height: Rems,
    pub audio_bar_height: Rems,
    pub lightbox_header_height: Rems,
    pub lightbox_max_width: Rems,
    pub table_col_min_width: Rems,
    pub table_col_max_width: Rems,
    pub lightbox_scrim: Hsla,
    pub lightbox_surface: Hsla,
}

#[derive(Debug, Clone)]
pub struct SovraTokens {
    pub cockpit: CockpitTokens,
    pub diff: DiffTokens,
    pub media: MediaTokens,
    pub accent: AccentTokens,
    pub tiles: TileTokens,
    pub space: SpaceTokens,
    pub radius: RadiusTokens,
    pub layout: LayoutTokens,
    pub motion: MotionTokens,
    pub chat: ChatTokens,
    pub graph: GraphTokens,
    pub training: TrainingTokens,
    pub board: std::rc::Rc<super::workflow::BoardTokens>,
    pub map: MapTokens,
    pub text_secondary: Hsla,
    pub canvas: Hsla,
    pub chrome: Hsla,
    /// What floats over a page: a see-through tint. Not for the page's own content.
    pub glass: Hsla,
    pub glass_edge: Hsla,
    pub glass_shadow: BoxShadow,
    pub subtle: Hsla,
    pub matte: Hsla,
    pub elevated: Hsla,
    pub material_border: Hsla,
    pub material_border_strong: Hsla,
    pub elevated_shadow: BoxShadow,
    pub button_shadow: BoxShadow,
    pub button_shadow_hover: BoxShadow,
    pub assistant_background: Hsla,
    pub user_bubble_background: Hsla,
    pub hero_banner_background: Hsla,
    /// Behind what Sovra itself says in an empty chat. Nothing else uses it, so the
    /// colour always means "Sovra is talking to you".
    pub speech: Hsla,
    pub speech_foreground: Hsla,
    pub nav_active_background: Hsla,
    pub status_pill_background: Hsla,
    pub code_background: Hsla,
    /// The sixteen named colours a terminal program can ask for (black, red, green,
    /// yellow, blue, magenta, cyan, white, then their bright forms). Each is readable
    /// as text on `code_background` in its theme, so "black" and "white" are inks,
    /// not the literal colours.
    pub terminal: [Hsla; 16],
    /// Text closer than this in lightness to the background a terminal program
    /// painted behind it is redrawn in the pane's light or dark colour.
    pub terminal_min_lightness_gap: f32,
    /// QR codes stay black on white in both themes: phone cameras read that reliably.
    pub scan_code_dark: Hsla,
    pub scan_code_light: Hsla,
}

/// Authored in the 16px reference pixels of the source design, stored as rems.
fn rem(reference_px: f32) -> Rems {
    Rems(reference_px / 16.)
}

/// Everything the tokens are derived from: theme mode, text size, reduced motion.
type TokenInputs = (ThemeMode, bool, u32, bool);

thread_local! {
    /// The tokens last built and what they were built from. Views ask for the
    /// tokens several times per element; they change only with the theme mode,
    /// the text size or the reduced-motion setting, so they are built once and
    /// copied out (plain numbers and colours) until one of those changes.
    static BUILT: std::cell::RefCell<Option<(TokenInputs, SovraTokens)>> =
        const { std::cell::RefCell::new(None) };
}

/// Derive from the current GPUI mode, avoiding a second mutable theme global.
pub fn tokens(cx: &App) -> SovraTokens {
    let theme = cx.theme();
    let inputs: TokenInputs = (
        theme.mode,
        theme.is_dark(),
        f32::from(theme.font_size).to_bits(),
        cx.reduce_motion(),
    );
    BUILT.with(|built| {
        let mut built = built.borrow_mut();
        match built.as_ref() {
            Some((from, tokens)) if *from == inputs => tokens.clone(),
            _ => {
                let tokens = build_tokens(cx);
                *built = Some((inputs, tokens.clone()));
                tokens
            }
        }
    })
}

fn build_tokens(cx: &App) -> SovraTokens {
    let p = palette::palette(cx.theme().mode);
    let dark = cx.theme().is_dark();
    let canvas = colour(p.canvas);
    let glass = palette::glass(cx.theme().mode);
    // Light caught on the edge of the dark glass, a hint of shade round the white one.
    let glass_edge = if dark {
        colour(WHITE).alpha(0.14)
    } else {
        colour(0x4c_1d_95).alpha(0.1)
    };
    let root = cx.theme().font_size / px(super::responsive::BASE_FONT_SIZE);
    let radius = |reference_px: f32| px(reference_px * root);
    let layer = |opacity| canvas.blend(colour(WHITE).alpha(opacity));
    let shadow = |y, blur, spread, opacity| BoxShadow {
        color: colour(if dark { BLACK } else { 0x4c_1d_95 }).alpha(opacity),
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(spread),
        inset: false,
    };
    let duration = |ms| {
        if cx.reduce_motion() {
            Duration::ZERO
        } else {
            Duration::from_millis(ms)
        }
    };
    let green = colour(0x22_c5_5e);
    let red = colour(0xef_44_44);
    let tiles = {
        // Light: pale wash with a deep ink. Dark: the hue at low strength on the
        // canvas with a light ink. Both keep the ink at 4.5:1 or better.
        let tone = |hue: u32, light_ink: u32, dark_ink: u32| TileTone {
            background: if dark {
                canvas.blend(colour(hue).alpha(0.2))
            } else {
                colour(WHITE).blend(colour(hue).alpha(0.13))
            },
            foreground: colour(if dark { dark_ink } else { light_ink }),
        };
        TileTokens {
            neutral: tone(0x64_74_8b, 0x33_41_55, 0xcb_d5_e1),
            categories: [
                tone(VIOLET, VIOLET_DEEP, 0xc4_b5_fd),
                tone(0x0e_a5_e9, 0x07_59_85, 0x7d_d3_fc),
                tone(0x22_c5_5e, 0x16_65_34, 0x86_ef_ac),
                tone(0xf5_9e_0b, 0x92_40_0e, 0xfc_d3_4d),
                tone(0xf4_72_b6, 0x9d_17_4d, 0xf9_a8_d4),
                tone(0x14_b8_a6, 0x11_5e_59, 0x5e_ea_d4),
            ],
        }
    };
    let status_pill_background = if dark {
        canvas.blend(colour(0x22_c5_5e).alpha(0.18))
    } else {
        colour(0xdc_fc_e7)
    };
    let thinking_pill = if dark {
        canvas.blend(colour(VIOLET_LIGHT).alpha(0.12))
    } else {
        colour(0xf1_ea_ff)
    };
    SovraTokens {
        cockpit: CockpitTokens {
            column_width: rem(860.),
            gutter: rem(28.),
            band_pad: rem(14.),
            title_height: rem(40.),
            presence_height: rem(82.),
            seat_width: rem(256.),
            seat_min_width: rem(192.),
            ring: rem(34.),
            ring_calm: rem(40.),
            ring_front: rem(52.),
            avatar_small: rem(20.),
            label_width: rem(86.),
            calm_name_width: rem(210.),
            unarmed_opacity: 0.4,
            idle_opacity: 0.72,
            rail_width: rem(392.),
            rail_width_narrow: rem(272.),
            rail_pad: rem(18.),
            calm_mark: rem(56.),
            calm_sign: rem(26.),
            talk_min_height: rem(160.),
            talk_floor: rem(96.),
            bubble_width: rem(560.),
            talk_row: rem(28.),
            fold_height: rem(26.),
            switch_height: rem(22.),
            pill_height: rem(24.),
            chip_height: rem(32.),
            chip_max_width: rem(300.),
            box_min_height: rem(52.),
            mark: rem(8.),
            line_mark: rem(18.),
            key_cap: rem(17.),
            dismiss: rem(26.),
            turn_button: rem(30.),
            edge: rem(3.),
            gap: rem(10.),
            gap_small: rem(5.),
            inset: rem(12.),
            inset_row: rem(7.),
            inset_seat: rem(9.),
            card_gap: rem(9.),
            card_pad_end: rem(14.),
            fact_gap: rem(3.),
            tile: rem(24.),
            chip_pad: rem(9.),
            monogram_share: 0.29,
            monogram_inset: 0.13,
            ring_share: 2.6 / 44.,
            key_radius: radius(5.),
            chip_radius: radius(7.),
            line_radius: radius(10.),
            row_radius: radius(12.),
            tones: StateTones {
                needs: StateTone {
                    line: colour(p.warning),
                    ground: colour(if dark { 0x36_26_0f } else { 0xfd_ee_d2 }),
                    ink: tiles.categories[3].foreground,
                },
                stuck: StateTone {
                    line: colour(p.danger),
                    ground: colour(if dark { 0x32_20_27 } else { 0xf5_e6_ea }),
                    ink: colour(p.danger),
                },
                ready: StateTone {
                    line: colour(p.success),
                    ground: status_pill_background,
                    ink: tiles.categories[2].foreground,
                },
                working: StateTone {
                    line: colour(VIOLET_LIGHT),
                    ground: thinking_pill,
                    ink: tiles.categories[0].foreground,
                },
                idle: StateTone {
                    line: colour(p.control_border),
                    ground: cx.theme().button,
                    ink: colour(p.muted_text),
                },
            },
            // The drawing's dark sign on every strong colour; the light theme's
            // strong colours are deep, so the sign on them is white.
            badge_ink: colour(if dark { 0x0b_09_10 } else { WHITE }),
            key_ground: if dark {
                colour(WHITE).alpha(0.16)
            } else {
                colour(p.text).alpha(0.10)
            },
            key_ground_primary: colour(WHITE).alpha(0.22),
            key_opacity: 0.85,
            control_edge: colour(p.control_border),
        },
        diff: DiffTokens {
            added_background: green.alpha(if dark { 0.16 } else { 0.12 }),
            removed_background: red.alpha(if dark { 0.16 } else { 0.10 }),
            added_text: colour(if dark { 0x86_ef_ac } else { 0x15_80_3d }),
            removed_text: colour(if dark { 0xfc_a5_a5 } else { 0xb9_1c_1c }),
            max_height: rem(360.),
            drawing_max_height: rem(640.),
            picker_width: rem(208.),
        },
        media: MediaTokens {
            card_max_width: rem(560.),
            inline_image_max_height: rem(320.),
            inline_preview_max_height: rem(220.),
            audio_bar_height: rem(6.),
            lightbox_header_height: rem(52.),
            lightbox_max_width: rem(1080.),
            table_col_min_width: rem(96.),
            table_col_max_width: rem(220.),
            lightbox_scrim: colour(BLACK).alpha(if dark { 0.80 } else { 0.62 }),
            lightbox_surface: if dark {
                colour(p.surface)
            } else {
                colour(WHITE)
            },
        },
        accent: AccentTokens {
            violet: colour(VIOLET),
            violet_deep: colour(VIOLET_DEEP),
            violet_light: colour(VIOLET_LIGHT),
            lilac: colour(LILAC),
            lilac_light: colour(0xd7_c2_f7),
            indigo: colour(INDIGO),
            cyan: colour(0x22_d3_ee),
            pink: colour(0xf4_72_b6),
            green: colour(0x22_c5_5e),
            amber: colour(0xf5_9e_0b),
            red: colour(0xef_44_44),
            sky: colour(0x0e_a5_e9),
            slate: colour(0x64_74_8b),
        },
        tiles,
        space: SpaceTokens {
            hair: rem(2.),
            compact: rem(4.),
            snug: rem(6.),
            small: rem(8.),
            medium: rem(16.),
            large: rem(24.),
            extra: rem(32.),
            section: rem(48.),
        },
        radius: RadiusTokens {
            small: radius(8.),
            // Half a control's height: a pill at its usual size, and still softly
            // rounded when its words wrap onto a second line.
            button: radius(18.),
            input: radius(14.),
            card: radius(20.),
            panel: radius(28.),
            pill: radius(999.),
        },
        layout: LayoutTokens {
            hairline: px(1.),
            catalog_row_height: rem(116.),
            catalog_min_height: rem(204.),
            detail_width: rem(360.),
            filter_width: rem(160.),
            reading_width: rem(768.),
            content_min_width: rem(400.),
            card_min_width: rem(224.),
            kanban_lane_width: rem(144.),
            team_dock_max_height: rem(132.),
            composer_menu_width: rem(240.),
            speech_width: rem(320.),
            notification_panel_width: rem(360.),
            notification_panel_max_height: rem(460.),
            popover_reserve: rem(72.),
            badge_size: rem(16.),
            composer_menu_max_height: rem(320.),
            composer_menu_compact_max_height: rem(144.),
            tour_card_max_height: rem(380.),
            approval_card_share: 0.5,
            tour_progress: rem(4.),
            research_progress_height: rem(5.),
            research_step_badge: rem(22.),
            research_live_dot: rem(7.),
            scan_code: rem(272.),
            card_max_width: rem(560.),
            pane_min_height: rem(320.),
            pane_tail_min_height: rem(112.),
            pane_request_max_height: rem(144.),
            pane_request_column_max_height: rem(240.),
            dialog_width: rem(432.),
            modal_width: rem(560.),
            side_panel_width: rem(260.),
            list_measured_beyond: rem(240.),
            history_rail_min_height: rem(200.),
            command_menu_height: rem(128.),
            index_preview_height: rem(280.),
            attachment_width: rem(240.),
            attachment_preview: rem(40.),
            page_width: rem(1080.),
            control_height: rem(36.),
            compact_control_height: rem(28.),
            // The macOS default (medium) sidebar row is 28pt (HIG → Sidebars); nine
            // destinations must leave the chat history visible at the default window.
            navigation_height: rem(28.),
            icon_small: rem(20.),
            icon_medium: rem(24.),
            icon_tile: rem(40.),
            profile_avatar: rem(32.),
            logo_small: rem(28.),
            logo_medium: rem(44.),
            logo_hero: rem(56.),
            status_height: rem(26.),
            status_model_width: rem(160.),
            sidebar_width: rem(256.),
            companion_width: rem(416.),
            history_compact_width: rem(56.),
            inspector_width: rem(320.),
            window_width: px(1280.),
            window_height: px(820.),
            window_max_width: px(1600.),
            window_max_height: px(1040.),
            window_min_width: px(640.),
            window_min_height: px(420.),
        },
        motion: MotionTokens {
            enter: duration(240),
            exit: duration(160),
            press: duration(100),
            control: duration(180),
            material: duration(220),
            help_hint: duration(4000),
            hop: duration(420),
            hop_height: px(if cx.reduce_motion() { 0. } else { 6. }),
            enter_distance: px(if cx.reduce_motion() { 0. } else { 8. }),
        },
        chat: ChatTokens {
            column_width: rem(736.),
            composer_line: rem(20.),
            avatar: rem(28.),
            avatar_ring_offset: rem(3.),
            row_gap: rem(16.),
            message_padding: rem(11.),
            // Authorship is conveyed by alignment and the avatar; a quiet fill
            // keeps long conversations from becoming a wall of brand colour.
            user_bubble: colour(p.hover).into(),
            user_bubble_foreground: colour(p.text),
            user_bubble_radius: radius(20.),
            user_bubble_tail_radius: radius(6.),
            user_bubble_shadow: shadow(0., 0., 0., 0.),
            avatar_ring: colour(VIOLET_LIGHT).alpha(0.55),
            thinking_pill,
            thinking_rule: colour(VIOLET_LIGHT).alpha(0.3),
            thinking_max_height: rem(240.),
            terminal_output_max_height: rem(320.),
            composer_background: glass,
            // The box has the edge of all glass. The violet line shows only with the focus.
            composer_border: glass_edge,
            composer_focus_border: colour(VIOLET).alpha(0.6),
            composer_focus_glow: BoxShadow {
                color: colour(VIOLET).alpha(0.2),
                offset: point(px(0.), px(0.)),
                blur_radius: px(15.),
                spread_radius: px(0.),
                inset: false,
            },
            composer_radius: radius(26.),
            send_size: rem(36.),
            input_wave_height: rem(24.),
            input_wave_bar_width: rem(3.),
            input_wave_bar_min_height: rem(3.),
            input_wave_gap: rem(3.),
            send_ready_background: colour(if dark { WHITE } else { 0x0a_0a_0f }),
            send_ready_foreground: colour(if dark { 0x0a_0a_0f } else { WHITE }),
            send_idle_foreground: colour(p.secondary_text),
            stop_background: colour(0xdc_26_26),
            code_radius: radius(6.),
            action_idle_opacity: 1.0,
            welcome_width: rem(720.),
        },
        graph: GraphTokens {
            height: rem(560.),
            compact_height: rem(400.),
            timeline_height: rem(168.),
            timeline_compact_height: rem(72.),
            timeline_lane: rem(32.),
            timeline_dot: rem(8.),
            timeline_label_width: rem(120.),
            node: rem(12.),
            node_max: rem(30.),
            chat_node: rem(22.),
            hit: rem(28.),
            link_marker: rem(10.),
            label_width: rem(200.),
            focused_label_width: rem(300.),
            legend_swatch: rem(10.),
            line: px(1.5),
            line_focus: px(2.5),
            ring: px(2.),
            faded: 0.32,
            zoom_min: 0.5,
            zoom_max: 3.0,
            zoom_step: 1.25,
            zoom_labels: 1.6,
            backdrop: if dark {
                canvas.blend(colour(INDIGO).alpha(0.07))
            } else {
                colour(0xfa_f8_ff)
            },
            grid: colour(if dark { WHITE } else { 0x4c_1d_95 }).alpha(if dark {
                0.05
            } else {
                0.06
            }),
            detail: colour(if dark { VIOLET_LIGHT } else { VIOLET }),
            chat: colour(0x0e_a5_e9),
            focus: colour(if dark { WHITE } else { VIOLET_DEEP }),
            halo: colour(VIOLET).alpha(if dark { 0.32 } else { 0.22 }),
            label: if dark { colour(p.hover) } else { colour(WHITE) },
            subject: colour(if dark { 0x34_d3_99 } else { 0x05_96_69 }),
            message: colour(if dark { 0xfb_bf_24 } else { 0xd9_77_06 }),
            version: colour(if dark { 0xf4_72_b6 } else { 0xdb_27_77 }),
            saved_from: colour(if dark { 0x38_bd_f8 } else { 0x02_84_c7 }),
        },
        training: TrainingTokens {
            chart_height: rem(240.),
            chart_compact_height: rem(168.),
            tile_width: rem(152.),
            field_width: rem(168.),
            sample_max_height: rem(192.),
            legend_mark: rem(16.),
            legend_mark_height: rem(3.),
        },
        board: std::rc::Rc::new(super::workflow::board(cx.theme().mode)),
        map: MapTokens {
            width: rem(560.),
            height: rem(315.),
            pin_size: rem(28.),
            pin_half: rem(14.),
            pin_bg: colour(if dark { VIOLET } else { VIOLET_DEEP }),
            pin_fg: colour(WHITE),
            pin_selected_bg: colour(if dark { WHITE } else { 0x1e_1b_4b }),
            pin_selected_fg: colour(if dark { 0x1e_1b_4b } else { WHITE }),
            pin_ring: colour(if dark { 0x0011_1216 } else { WHITE }),
            overlay_bg: colour(if dark { 0x0011_1216 } else { WHITE }).alpha(0.88),
            overlay_fg: colour(p.text),
        },
        text_secondary: colour(p.secondary_text),
        canvas,
        chrome: colour(p.side),
        glass,
        glass_edge,
        glass_shadow: shadow(10., 30., -12., if dark { 0.55 } else { 0.18 }),
        // Halfway to `matte`: it has no outline, so its tone has to be seen.
        subtle: colour(if dark { 0x19_16_21 } else { 0xf6_f3_fc }),
        matte: colour(p.surface),
        elevated: colour(if dark { p.hover } else { WHITE }),
        material_border: colour(if dark { WHITE } else { 0x4c_1d_95 }).alpha(if dark {
            0.14
        } else {
            0.11
        }),
        material_border_strong: colour(if dark { WHITE } else { 0x4c_1d_95 }).alpha(if dark {
            0.22
        } else {
            0.2
        }),
        elevated_shadow: shadow(30., 72., -30., if dark { 0.82 } else { 0.28 }),
        button_shadow: shadow(2., 6., -2., if dark { 0.3 } else { 0.12 }),
        button_shadow_hover: shadow(3., 8., -2., if dark { 0.4 } else { 0.16 }),
        assistant_background: layer(if dark { 0.04 } else { 0.8 }),
        user_bubble_background: if dark {
            canvas.blend(colour(VIOLET).alpha(0.22))
        } else {
            colour(p.hover)
        },
        hero_banner_background: if dark {
            canvas.blend(colour(INDIGO).alpha(0.18))
        } else {
            colour(0xef_e8_ff)
        },
        nav_active_background: colour(p.hover),
        speech: colour(p.speech),
        speech_foreground: colour(p.speech_text),
        status_pill_background,
        // Code and diffs sit on a surface barely lifted from the canvas, as editors do.
        code_background: if dark {
            layer(0.035)
        } else {
            colour(p.surface)
        },
        terminal: if dark {
            [
                0x9a_9c_ac, 0xf8_71_71, 0x4a_de_80, 0xfb_bf_24, 0x7a_a2_f7, 0xc0_84_fc, 0x22_d3_ee,
                0xd4_d5_de, 0xb5_b6_c3, 0xfc_a5_a5, 0x86_ef_ac, 0xfd_e0_47, 0x93_c5_fd, 0xd8_b4_fe,
                0x67_e8_f9, 0xff_ff_ff,
            ]
        } else {
            [
                0x22_23_2c, 0xb9_1c_1c, 0x16_65_34, 0x85_4d_0e, 0x1d_4e_d8, 0x7e_22_ce, 0x15_5e_75,
                0x59_5b_6b, 0x4a_4c_5b, 0x99_1b_1b, 0x14_53_2d, 0x71_3f_12, 0x1e_40_af, 0x6b_21_a8,
                0x16_4e_63, 0x22_23_2c,
            ]
        }
        .map(colour),
        terminal_min_lightness_gap: 0.4,
        scan_code_dark: colour(0x00_00_00),
        scan_code_light: colour(WHITE),
    }
}
