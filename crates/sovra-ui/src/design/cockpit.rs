//! The Cockpit's shared pieces, built once so every band of that page draws the
//! same thing: a program's round mark, the filled pill of a state, a key cap, the
//! glass message pill and the line that says what just happened.
//!
//! Each is the chosen drawing's part of the same name; `docs/styling.md` →
//! Cockpit pieces lists them with the lines they come from. Sizes are the cockpit
//! tokens, so they follow the text size. A state is never said by colour alone:
//! each has a shape of its own (dot, triangle, tick, open ring, dash).

use std::f32::consts::{PI, TAU};
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    h_flex,
};
use gpui_kit::{
    App, Bounds, Div, ElementId, FontWeight, HighlightStyle, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, PathBuilder, Pixels, Point, Rems, RenderOnce, Role,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled, StyledText,
    TestSupportExt as _, Window, canvas, div, fill, point, prelude::FluentBuilder as _, px,
    relative, rems, size,
};
use sovra_core::code::board::AgentState;
use sovra_core::code::cockpit::{Need, monogram};
use sovra_core::code::engine;

use super::styles::{SovraStyled as _, Surface, TextRole, round_icon_button};
use super::tokens::{StateTone, TileTone, tokens};
use super::{is_rtl, moments};

/// The side of the square the drawing's ring is drawn in (`viewBox="0 0 44 44"`).
const RING_BOX: f32 = 44.;
/// The ring's radius in that square.
const RING_RADIUS: f32 = 20.;
/// The faint whole circle under the arc of a working session.
const TRACK_WIDTH: f32 = 2.;
/// On and off along the ring of a stuck session, in the square's units.
const STUCK_DASHES: [f32; 2] = [8., 5.5];
/// The one arc of a working session: on for 36, and off for the rest of the ring.
const WORKING_DASHES: [f32; 2] = [36., 90.];
/// The dots of an idle session.
const IDLE_DASHES: [f32; 2] = [1.5, 5.2];
const IDLE_RING_OPACITY: f32 = 0.8;
/// One turn of a working session's arc, and of the open ring in its pill.
const RING_TURN: Duration = Duration::from_millis(1800);
const MARK_TURN: Duration = Duration::from_millis(1200);
/// The turn goes in steps, as every turning sign in Sovra does.
const TURN_STEPS: u32 = 12;
/// The side of the square the drawing's small signs are drawn in.
const SIGN_BOX: f32 = 10.;
/// The words of a key cap: 10.5px in the drawing.
const KEY_TEXT: f32 = 0.65625;
/// The sign in a round mark and in a badge, against the mark's own size.
const SIGN_SHARE: f32 = 10. / 16.;

/// A piece that tests and the Development tools find by its id. More can be
/// added to it as to any other element.
pub type Piece = gpui_kit::base::ObservedElement<Stateful<Div>>;

/// How a session stands on the Cockpit. It says which colours and which shape
/// every piece draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// It waits for an answer.
    Needs,
    /// It gave up, or a check of its work fails.
    Stuck,
    /// It finished and its work waits to be looked at.
    Ready,
    Working,
    Idle,
}

impl Standing {
    pub const ALL: [Self; 5] = [
        Self::Needs,
        Self::Stuck,
        Self::Ready,
        Self::Working,
        Self::Idle,
    ];

    /// From why a session waits, else from where it stands on the board. A session
    /// that was answered here a moment ago does not wait, whatever the board says.
    #[must_use]
    pub fn of(need: Option<Need>, state: AgentState) -> Self {
        match (need, state) {
            (Some(Need::Request), _) => Self::Needs,
            (Some(Need::Stuck | Need::CheckFailing), _) => Self::Stuck,
            (Some(Need::Ready), _) => Self::Ready,
            (None, AgentState::Working) => Self::Working,
            (
                None,
                AgentState::NeedsYou | AgentState::Stuck | AgentState::Finished | AgentState::Quiet,
            ) => Self::Idle,
        }
    }

    /// Its three colours in the theme that shows.
    #[must_use]
    pub fn tone(self, cx: &App) -> StateTone {
        let tones = tokens(cx).cockpit.tones;
        match self {
            Self::Needs => tones.needs,
            Self::Stuck => tones.stuck,
            Self::Ready => tones.ready,
            Self::Working => tones.working,
            Self::Idle => tones.idle,
        }
    }

    /// The state in words, after a program's name in a mark's accessible name.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Self::Needs => "needs you",
            Self::Stuck => "stuck",
            Self::Ready => "ready",
            Self::Working => "working",
            Self::Idle => "idle",
        }
    }
}

/// The tile a program's letters stand on, by the engine's id: amber for Claude,
/// neutral for Codex, sky for Grok, teal for `OpenCode`, pink for Antigravity and
/// violet for Sovra's own helper (`None`). A program without a tone of its own
/// is neutral.
#[must_use]
pub fn program_tone(engine: Option<&str>, cx: &App) -> TileTone {
    let tiles = tokens(cx).tiles;
    match engine {
        None => tiles.categories[0],
        Some("claude") => tiles.categories[3],
        Some("grok") => tiles.categories[1],
        Some("opencode") => tiles.categories[5],
        Some("antigravity") => tiles.categories[4],
        Some(_) => tiles.neutral,
    }
}

/// Where a program's mark stands, which says how large it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AvatarSize {
    /// Before one line of the conversation: 20.
    Line,
    /// Beside a whole reply: 28.
    Reply,
    /// In a seat of the presence bar: 34.
    Seat,
    /// In a row of the calm screen: 40.
    Calm,
    /// On the session in front: 52.
    Front,
}

impl AvatarSize {
    #[must_use]
    pub fn rems(self, cx: &App) -> Rems {
        let t = tokens(cx);
        match self {
            Self::Line => t.cockpit.avatar_small,
            Self::Reply => t.chat.avatar,
            Self::Seat => t.cockpit.ring,
            Self::Calm => t.cockpit.ring_calm,
            Self::Front => t.cockpit.ring_front,
        }
    }
}

/// A program's round mark: its letters on its own tile. With [`Avatar::standing`]
/// it has the ring of the session's state round it, and a solid badge when the
/// session needs the person, is stuck or is ready.
#[derive(Debug, IntoElement)]
pub struct Avatar {
    id: ElementId,
    engine: Option<String>,
    size: AvatarSize,
    standing: Option<Standing>,
    on: Surface,
    turns: bool,
    label: Option<SharedString>,
}

/// The mark of the program with this engine id; `None` is Sovra's own helper.
/// Plain letters on a tile until it is given a [`Avatar::standing`].
pub fn avatar(id: impl Into<ElementId>, engine: Option<&str>, size: AvatarSize) -> Avatar {
    Avatar {
        id: id.into(),
        engine: engine.map(str::to_owned),
        size,
        standing: None,
        on: Surface::Chrome,
        turns: false,
        label: None,
    }
}

impl Avatar {
    /// Draws the ring of this state round the letters, and its badge.
    #[must_use]
    pub fn standing(mut self, standing: Standing) -> Self {
        self.standing = Some(standing);
        self
    }

    /// The surface the mark stands on, which the badge's halo takes. The
    /// presence bar's is [`Surface::Chrome`], which is what it is without this.
    #[must_use]
    pub fn on(mut self, surface: Surface) -> Self {
        self.on = surface;
        self
    }

    /// The arc of a working session goes round. It stands still in the presence
    /// bar, where many of them would move at once.
    #[must_use]
    pub fn turning(mut self, turns: bool) -> Self {
        self.turns = turns;
        self
    }

    /// What a screen reader calls it, instead of the program and its state.
    #[must_use]
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }
}

impl RenderOnce for Avatar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        let size = self.size.rems(cx);
        let engine = self.engine.as_deref();
        let tile = program_tone(engine, cx);
        let label = self.label.unwrap_or_else(|| {
            let program = engine.map_or(engine::BUILT_IN_NAME, |id| {
                engine::engine(id).map_or(id, |known| known.name)
            });
            match self.standing {
                Some(standing) => format!("{program}, {}", standing.word()).into(),
                None => SharedString::from(program.to_owned()),
            }
        });
        let disc = h_flex()
            .absolute()
            .items_center()
            .justify_center()
            .rounded(t.radius.pill)
            .bg(tile.background)
            .text_color(tile.foreground)
            .font_family(cx.theme().font_family.clone())
            .text_size(Rems(size.0 * t.cockpit.monogram_share))
            .line_height(relative(1.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(monogram(engine));
        let mark = div()
            .id(self.id)
            .test_support()
            .role(Role::Image)
            .aria_label(label)
            .relative()
            .flex_shrink_0()
            .size(size);
        let Some(standing) = self.standing else {
            return mark.child(disc.inset_0());
        };
        let tone = standing.tone(cx);
        let turn = if standing == Standing::Working && self.turns {
            moments::step(window.current_view(), RING_TURN, TURN_STEPS, cx)
        } else {
            0
        };
        let inset = Rems(size.0 * t.cockpit.monogram_inset);
        mark.child(
            ring(
                standing,
                tone.line,
                cx.theme().border,
                t.cockpit.ring_share,
                turn,
            )
            .absolute()
            .inset_0(),
        )
        .child(disc.inset(inset))
        .children(badge(standing, tone.line, self.on, cx))
    }
}

/// A whole circle round `centre` that begins at `start`, so a pattern of dashes
/// begins there too.
fn circle(
    centre: Point<Pixels>,
    radius: Pixels,
    start: f32,
    width: Pixels,
    dashes: Option<[Pixels; 2]>,
) -> Option<gpui_kit::Path<Pixels>> {
    let mut path = PathBuilder::stroke(width);
    if let Some(dashes) = dashes {
        path = path.dash_array(&dashes);
    }
    let at = |angle: f32| {
        point(
            centre.x + radius * angle.cos(),
            centre.y + radius * angle.sin(),
        )
    };
    let radii = point(radius, radius);
    path.move_to(at(start));
    path.arc_to(radii, px(0.), false, true, at(start + PI));
    path.arc_to(radii, px(0.), false, true, at(start + TAU));
    path.build().ok()
}

/// The ring of a state: whole for a session that needs the person or is ready,
/// dashed for a stuck one, one arc over a faint track for a working one and
/// dotted for an idle one. `turn` is how far round the arc is, in [`TURN_STEPS`].
/// A pattern begins at the ring's end side, at three o'clock, as the drawing's
/// does, so an arc that stands still is where the drawing has it.
fn ring(
    standing: Standing,
    line: Hsla,
    track: Hsla,
    share: f32,
    turn: u32,
) -> gpui_kit::Canvas<()> {
    canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, (), window, _| {
            let side = bounds.size.width.min(bounds.size.height);
            let unit = side / RING_BOX;
            let centre = bounds.center();
            let radius = unit * RING_RADIUS;
            let dashes = |pattern: [f32; 2]| Some(pattern.map(|length| unit * length));
            #[expect(clippy::cast_precision_loss, reason = "a step is below twelve")]
            let start = TAU * (turn as f32 / TURN_STEPS as f32);
            let (dashes, colour) = match standing {
                Standing::Needs | Standing::Ready => (None, line),
                Standing::Stuck => (dashes(STUCK_DASHES), line),
                Standing::Working => {
                    if let Some(path) = circle(centre, radius, 0., unit * TRACK_WIDTH, None) {
                        window.paint_path(path, track);
                    }
                    (dashes(WORKING_DASHES), line)
                }
                Standing::Idle => (dashes(IDLE_DASHES), line.opacity(IDLE_RING_OPACITY)),
            };
            if let Some(path) = circle(centre, radius, start, side * share, dashes) {
                window.paint_path(path, colour);
            }
        },
    )
}

/// The solid badge at the foot of a mark: a dot for a session that needs the
/// person, an exclamation mark in a square for a stuck one, a tick for a ready
/// one. A working or idle session has none.
fn badge(standing: Standing, line: Hsla, on: Surface, cx: &App) -> Option<Div> {
    let t = tokens(cx);
    // A stuck session's badge is a square with soft corners, the others a disc.
    let (sign, corners) = match standing {
        Standing::Needs => (Sign::Dot, t.radius.pill),
        Standing::Stuck => (Sign::Bang, t.cockpit.key_radius),
        Standing::Ready => (Sign::Tick, t.radius.pill),
        Standing::Working | Standing::Idle => return None,
    };
    // The halo is the badge's own edge in the colour of what it stands on, so the
    // box is that much larger than the badge and stands that much further out.
    let halo = t.space.hair;
    let side = Rems(t.layout.badge_size.0 + halo.0 * 2.);
    let out = Rems(-(t.cockpit.edge.0 + halo.0));
    let glyph = Rems(t.layout.badge_size.0 * SIGN_SHARE);
    Some(
        h_flex()
            .absolute()
            .bottom(out)
            .map(|badge| {
                if is_rtl(cx) {
                    badge.left(out)
                } else {
                    badge.right(out)
                }
            })
            .size(side)
            .items_center()
            .justify_center()
            .rounded(corners)
            .bg(line)
            .border_2()
            .border_color(on.ground(cx))
            .child(sign_of(sign, t.cockpit.badge_ink).size(glyph)),
    )
}

/// The small signs the drawing draws itself, so they are the same weight at
/// every size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sign {
    Dot,
    Bang,
    Tick,
    Triangle,
    /// Three quarters of a ring, beginning this many [`TURN_STEPS`] round.
    OpenRing(u32),
}

fn sign_of(sign: Sign, colour: Hsla) -> gpui_kit::Canvas<()> {
    canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, (), window, _| {
            let side = bounds.size.width.min(bounds.size.height);
            let unit = side / SIGN_BOX;
            let origin = point(
                bounds.center().x - side * 0.5,
                bounds.center().y - side * 0.5,
            );
            let at = |x: f32, y: f32| point(origin.x + unit * x, origin.y + unit * y);
            let disc = |centre: Point<Pixels>, radius: Pixels| {
                fill(
                    Bounds::new(
                        point(centre.x - radius, centre.y - radius),
                        size(radius * 2., radius * 2.),
                    ),
                    colour,
                )
                .corner_radii(radius)
            };
            let line = |points: &[Point<Pixels>], width: f32| {
                let mut path = PathBuilder::stroke(unit * width);
                let mut points = points.iter();
                path.move_to(*points.next()?);
                for to in points {
                    path.line_to(*to);
                }
                path.build().ok()
            };
            match sign {
                Sign::Dot => window.paint_quad(disc(at(5., 5.), unit * 2.2)),
                Sign::Bang => {
                    if let Some(path) = line(&[at(5., 2.), at(5., 5.6)], 1.9) {
                        window.paint_path(path, colour);
                    }
                    window.paint_quad(disc(at(5., 8.05), unit * 0.95));
                }
                Sign::Tick => {
                    if let Some(path) = line(&[at(2., 5.3), at(4., 7.3), at(8., 2.7)], 1.8) {
                        window.paint_path(path, colour);
                    }
                }
                Sign::Triangle => {
                    let mut path = PathBuilder::fill();
                    path.add_polygon(&[at(5., 0.), at(10., 10.), at(0., 10.)], true);
                    if let Ok(path) = path.build() {
                        window.paint_path(path, colour);
                    }
                }
                Sign::OpenRing(turn) => {
                    let radius = unit * 3.75;
                    let round = f32::from(radius) * TAU;
                    #[expect(clippy::cast_precision_loss, reason = "a step is below twelve")]
                    let start = TAU * (turn as f32 / TURN_STEPS as f32);
                    let dashes = Some([px(round * 0.75), px(round * 0.25)]);
                    if let Some(path) = circle(at(5., 5.), radius, start, unit * 2.5, dashes) {
                        window.paint_path(path, colour);
                    }
                }
            }
        },
    )
}

/// The shape that says a state before its words: a dot for a session that needs
/// the person, a triangle for a stuck one, a tick for a ready one, an open ring
/// that turns for a working one and a dash for an idle one.
#[derive(Debug, IntoElement)]
pub struct StateMark(Standing);

/// The shape of `standing` in its strong colour.
#[must_use]
pub fn state_mark(standing: Standing) -> StateMark {
    StateMark(standing)
}

impl RenderOnce for StateMark {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        let line = self.0.tone(cx).line;
        let side = t.cockpit.mark;
        let sign = match self.0 {
            Standing::Needs => {
                return div()
                    .flex_shrink_0()
                    .size(side)
                    .rounded(t.radius.pill)
                    .bg(line)
                    .into_any_element();
            }
            Standing::Idle => {
                return div()
                    .flex_shrink_0()
                    .w(side)
                    .h(t.space.hair)
                    .rounded(t.layout.hairline)
                    .bg(line)
                    .into_any_element();
            }
            Standing::Stuck => Sign::Triangle,
            Standing::Ready => Sign::Tick,
            Standing::Working => Sign::OpenRing(moments::step(
                window.current_view(),
                MARK_TURN,
                TURN_STEPS,
                cx,
            )),
        };
        sign_of(sign, line)
            .flex_shrink_0()
            .size(side)
            .into_any_element()
    }
}

/// What a tone pill holds: the shape, the words and a count in bold.
fn pill_parts(standing: Standing, label: SharedString, count: Option<usize>, cx: &App) -> Div {
    let t = tokens(cx);
    h_flex()
        .flex_shrink_0()
        .items_center()
        .gap(t.space.snug)
        .sovra_text(TextRole::Caption, cx)
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .child(state_mark(standing))
        .child(label)
        .children(count.map(|count| div().font_weight(FontWeight::BOLD).child(count.to_string())))
}

fn pill_says(label: &SharedString, count: Option<usize>) -> SharedString {
    count.map_or_else(|| label.clone(), |count| format!("{label} {count}").into())
}

/// A filled pill in the colours of a state, with that state's shape before its
/// words: "Needs you · waiting 4 min", "All clear", and with a count "Stuck 1".
pub fn tone_pill(
    id: impl Into<ElementId>,
    standing: Standing,
    label: impl Into<SharedString>,
    count: Option<usize>,
    cx: &App,
) -> Piece {
    let t = tokens(cx);
    let tone = standing.tone(cx);
    let label = label.into();
    h_flex()
        .id(id)
        .test_support()
        .role(Role::Status)
        .aria_label(pill_says(&label, count))
        .flex_shrink_0()
        .items_center()
        .h(t.cockpit.pill_height)
        .px(t.cockpit.gap)
        .rounded(t.radius.pill)
        .bg(tone.ground)
        .text_color(tone.ink)
        .child(pill_parts(standing, label, count, cx))
}

/// The same pill as something to press: a count in the title row, which shows the
/// first session that stands so.
pub fn tone_pill_button(
    id: impl Into<ElementId>,
    standing: Standing,
    label: impl Into<SharedString>,
    count: Option<usize>,
    cx: &App,
) -> Button {
    let t = tokens(cx);
    let tone = standing.tone(cx);
    let label = label.into();
    Button::new(id)
        .custom(
            ButtonCustomVariant::new(cx)
                .color(tone.ground)
                .foreground(tone.ink)
                .hover(tone.ground.blend(tone.ink.alpha(0.12)))
                .active(tone.ground.blend(tone.ink.alpha(0.2))),
        )
        // The toolkit thins a colour of our own at rest, so the ground is given again.
        .bg(tone.ground)
        .cursor_pointer()
        .rounded(t.radius.pill)
        .border_0()
        .flex_shrink_0()
        .h(t.cockpit.pill_height)
        .min_h(t.cockpit.pill_height)
        .px(t.cockpit.gap)
        .accessibility_label(pill_says(&label, count))
        .child(pill_parts(standing, label, count, cx))
}

/// What a key cap stands on, which says how it is tinted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyOn {
    /// A plain button, or words.
    Button,
    /// The filled button of a row.
    Primary,
    /// The bar of keys under the page.
    Bar,
}

/// The key that does what the button it stands in does, or what the words after
/// it say: `A`, `D`, `1`, `Z`. It takes the colour of the words around it. It is
/// not part of an accessible name: give the button its own.
pub fn key_cap(key: impl Into<SharedString>, on: KeyOn, cx: &App) -> Div {
    let t = tokens(cx);
    let (ground, seen) = match on {
        KeyOn::Button => (t.cockpit.key_ground, t.cockpit.key_opacity),
        KeyOn::Primary => (t.cockpit.key_ground_primary, t.cockpit.key_opacity),
        KeyOn::Bar => (cx.theme().button, 1.),
    };
    h_flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .min_w(t.cockpit.key_cap)
        .h(t.cockpit.key_cap)
        .px(t.space.compact)
        .rounded(t.cockpit.key_radius)
        .bg(ground)
        .opacity(seen)
        .font_family(cx.theme().font_family.clone())
        .text_size(rems(KEY_TEXT))
        .line_height(relative(1.))
        .font_weight(FontWeight::SEMIBOLD)
        .whitespace_nowrap()
        .child(key.into())
}

/// A round button of one sign on the plain button ground: previous and next in
/// the band, and the one that puts a status line away. `name` is what it does.
pub fn round_fill_button(
    id: impl Into<ElementId>,
    icon: IconName,
    size: Rems,
    name: impl Into<SharedString>,
    cx: &App,
) -> Button {
    let t = tokens(cx);
    let name = name.into();
    round_icon_button(id, size)
        .border_0()
        .flex_shrink_0()
        .icon(Icon::new(icon).size(Rems(size.0 * 0.5)))
        .text_color(t.text_secondary)
        .accessibility_label(name.clone())
        .tooltip(name)
}

/// The glass pill the Cockpit's message is written in: the chip that says who it
/// is for, the words and the round send button stand in it as one row. The violet
/// edge and glow show while the words have the keyboard (`focused`).
///
/// Add, in this order, a [`message_chip`], the text field without an edge of its
/// own (`.appearance(false).bordered(false)`, in a `flex_1().min_w_0()` box) and
/// a [`send_button`].
pub fn message_pill(id: impl Into<ElementId>, focused: bool, cx: &App) -> Piece {
    let t = tokens(cx);
    let c = &t.chat;
    h_flex()
        .id(id)
        .test_support()
        .w_full()
        .min_w_0()
        .items_center()
        .gap(t.space.small)
        .min_h(t.cockpit.box_min_height)
        .py(t.cockpit.inset_row)
        .px(t.space.small)
        .bg(c.composer_background)
        .rounded(c.composer_radius)
        .border_1()
        .border_color(if focused {
            c.composer_focus_border
        } else {
            c.composer_border
        })
        .shadow(vec![if focused {
            c.composer_focus_glow.clone()
        } else {
            t.glass_shadow.clone()
        }])
}

/// What the chip in the message pill says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChipKind {
    /// The message goes to a session: "To #1 checkout-validation".
    To,
    /// The words start a session: "+ New session".
    New,
    /// The words answer what the session asks, and are not a plain message.
    Answer,
    /// The words cannot go anywhere yet, and the chip says why.
    Problem,
}

/// A chip's ground, the colour of its quiet word and the colour of its name.
pub(super) fn chip_tones(kind: ChipKind, cx: &App) -> (Hsla, Hsla, Hsla) {
    let t = tokens(cx);
    let tones = t.cockpit.tones;
    match kind {
        ChipKind::To => (cx.theme().button, t.text_secondary, cx.theme().foreground),
        ChipKind::New => (
            cx.theme().button_active,
            cx.theme().foreground,
            cx.theme().foreground,
        ),
        ChipKind::Answer => (tones.needs.ground, tones.needs.ink, tones.needs.ink),
        ChipKind::Problem => (tones.stuck.ground, tones.stuck.ink, tones.stuck.ink),
    }
}

/// The chip at the start of the message pill. `lead` is the quiet word before the
/// name ("To"); the name is bold and is cut when it is long.
pub fn message_chip(
    id: impl Into<ElementId>,
    kind: ChipKind,
    lead: Option<&'static str>,
    name: impl Into<SharedString>,
    cx: &App,
) -> Piece {
    let t = tokens(cx);
    let name = name.into();
    let (ground, quiet, strong) = chip_tones(kind, cx);
    let says: SharedString =
        lead.map_or_else(|| name.clone(), |lead| format!("{lead} {name}").into());
    h_flex()
        .id(id)
        .test_support()
        .role(Role::Note)
        .aria_label(says)
        .flex_shrink(1.)
        .min_w_0()
        .max_w(t.cockpit.chip_max_width)
        .items_center()
        .gap(t.space.snug)
        .h(t.cockpit.chip_height)
        .px(t.chat.message_padding)
        .rounded(t.radius.pill)
        .bg(ground)
        .sovra_text(TextRole::Small, cx)
        .text_color(quiet)
        .whitespace_nowrap()
        .when(kind == ChipKind::New, |chip| {
            chip.child(
                Icon::new(IconName::Plus)
                    .size(t.cockpit.inset)
                    .flex_shrink_0(),
            )
        })
        .children(lead.map(|lead| div().flex_shrink_0().child(lead)))
        .child(
            div()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(strong)
                .child(name),
        )
}

/// The round arrow that sends what is in the message pill. It turns solid when
/// there are words (`ready`) and cannot be pressed before. Give it its accessible
/// name, its tooltip and what a press does.
pub fn send_button(id: impl Into<ElementId>, ready: bool, cx: &App) -> Button {
    send_button_pressable(id, ready, cx).disabled(!ready)
}

/// The same arrow where a press without words still has something to say
/// ("Write a message first."): it looks idle until there are words, and can be
/// pressed all the while.
pub fn send_button_pressable(id: impl Into<ElementId>, ready: bool, cx: &App) -> Button {
    let c = &tokens(cx).chat;
    let send = round_icon_button(id, c.send_size)
        .border_0()
        .flex_shrink_0()
        .icon(IconName::ArrowUp);
    if ready {
        send.bg(c.send_ready_background)
            .text_color(c.send_ready_foreground)
    } else {
        // The toolkit draws a button that cannot be pressed on the ground of a
        // field; the drawing keeps the plain button ground under the quiet arrow.
        send.bg(cx.theme().button)
            .text_color(c.send_idle_foreground)
    }
}

/// What a small round mark before a line says, by its sign as much as by its
/// colour: a tick, an exclamation mark, a clock or a dot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoundMark {
    /// Something that worked: a tick on the green tile.
    Done,
    /// Something that did not: an exclamation mark on the red tint.
    Problem,
    /// Something that still waits: a clock on the violet tint.
    Held,
    /// Something that only happened, neither well nor badly: a dot on the plain
    /// button ground.
    Quiet,
}

/// The round tinted mark before a line that says what happened (the drawing's
/// `.ev i`, line 262, and the mark of a status line, 232-237): `size` across,
/// 16 (`layout.badge_size`) before an event row and 18 (`cockpit.line_mark`)
/// before a status line. It has no name of its own: the words beside it say it.
pub fn round_mark(kind: RoundMark, size: Rems, cx: &App) -> Div {
    let t = tokens(cx);
    let tones = t.cockpit.tones;
    // What was done is told on the green tile, as the drawing has it, which is a
    // shade apart from the ground of a Ready pill.
    let done = t.tiles.categories[2];
    let glyph = Rems(size.0 * SIGN_SHARE);
    let (ground, ink, sign) = match kind {
        RoundMark::Done => (
            done.background,
            done.foreground,
            sign_of(Sign::Tick, done.foreground)
                .size(glyph)
                .into_any_element(),
        ),
        RoundMark::Problem => (
            tones.stuck.ground,
            tones.stuck.ink,
            sign_of(Sign::Bang, tones.stuck.ink)
                .size(glyph)
                .into_any_element(),
        ),
        RoundMark::Held => (
            tones.working.ground,
            tones.working.ink,
            Icon::new(IconName::Clock).size(glyph).into_any_element(),
        ),
        RoundMark::Quiet => (
            tones.idle.ground,
            tones.idle.ink,
            sign_of(Sign::Dot, tones.idle.ink)
                .size(glyph)
                .into_any_element(),
        ),
    };
    h_flex()
        .flex_shrink_0()
        .size(size)
        .items_center()
        .justify_center()
        .rounded(t.radius.pill)
        .bg(ground)
        .text_color(ink)
        .child(sign)
}

/// What a status line is about, which says its mark and its edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    /// An answer that is held and not sent yet: a clock, and a dashed edge.
    Held,
    /// What was sent or done: a tick.
    Done,
    /// News of a session that is not in front: its state's shape, and a start
    /// edge in its colour.
    About(Standing),
    /// Something that did not work.
    Problem,
}

/// One line under the band that says what just happened: "**Allow once for #1
/// Claude** · sends in 5 s. Now showing #2 Codex." `lead` is read first and
/// stands out; `rest` is quieter. Add the line's buttons as children: they
/// stand at its end.
pub fn status_line(
    id: impl Into<ElementId>,
    kind: LineKind,
    lead: impl Into<SharedString>,
    rest: impl Into<SharedString>,
    cx: &App,
) -> Piece {
    line_with(id, kind, lead, rest, LineWords::Beside, cx)
}

/// A status line that asks something, over a message box: the same line, whose
/// words keep a width they can be read at, so the buttons added to it go under
/// them where the pane is narrow. With `one_line` (a short window) the words
/// stay on one line and are cut at its end; give the line the whole sentence
/// as its accessible name then.
pub fn status_line_asking(
    id: impl Into<ElementId>,
    kind: LineKind,
    lead: impl Into<SharedString>,
    rest: impl Into<SharedString>,
    one_line: bool,
    cx: &App,
) -> Piece {
    let words = if one_line {
        LineWords::Cut
    } else {
        LineWords::Roomy
    };
    line_with(id, kind, lead, rest, words, cx)
}

/// How the words of a status line share it with its buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LineWords {
    /// They wrap in whatever the buttons leave.
    Beside,
    /// They wrap and keep `ASKING_WORDS`; the buttons go under them before
    /// they get narrower.
    Roomy,
    /// One line, cut at its end.
    Cut,
}

/// The least width the words of a line that asks are read at.
const ASKING_WORDS: Rems = Rems(200. / 16.);

fn line_with(
    id: impl Into<ElementId>,
    kind: LineKind,
    lead: impl Into<SharedString>,
    rest: impl Into<SharedString>,
    fit: LineWords,
    cx: &App,
) -> Piece {
    let t = tokens(cx);
    let (lead, rest) = (lead.into(), rest.into());
    let mark = match kind {
        LineKind::Held => round_mark(RoundMark::Held, t.cockpit.line_mark, cx).into_any_element(),
        LineKind::Done => round_mark(RoundMark::Done, t.cockpit.line_mark, cx).into_any_element(),
        LineKind::Problem => {
            round_mark(RoundMark::Problem, t.cockpit.line_mark, cx).into_any_element()
        }
        LineKind::About(standing) => state_mark(standing).into_any_element(),
    };
    let says: SharedString = if rest.trim().is_empty() {
        lead.clone()
    } else {
        format!("{lead}{rest}").into()
    };
    let strong = HighlightStyle {
        color: Some(cx.theme().foreground),
        font_weight: Some(FontWeight::MEDIUM),
        ..HighlightStyle::default()
    };
    let words = StyledText::new(says.clone()).with_highlights([(0..lead.len(), strong)]);
    let edge = match kind {
        LineKind::About(standing) => Some(standing.tone(cx).line),
        LineKind::Held | LineKind::Done | LineKind::Problem => None,
    };
    h_flex()
        .id(id)
        .test_support()
        .role(Role::Status)
        .aria_label(says)
        .relative()
        .overflow_hidden()
        .w_full()
        .min_w_0()
        .items_center()
        .gap(t.cockpit.gap)
        .py(t.cockpit.inset_row)
        .pl(t.cockpit.inset)
        .pr(t.space.small)
        .rounded(t.cockpit.line_radius)
        .bg(t.subtle)
        .border_1()
        .map(|line| match kind {
            LineKind::Held => line.border_dashed().border_color(t.cockpit.control_edge),
            LineKind::Done | LineKind::Problem => line.border_color(cx.theme().border),
            // The coloured edge stands in place of the hairline on its side, and
            // the words keep their distance from it.
            LineKind::About(_) => {
                let line = line.border_color(cx.theme().border);
                let (near, far) = (
                    Rems(t.cockpit.inset.0 + t.cockpit.edge.0),
                    Rems(t.space.small.0 + t.cockpit.edge.0),
                );
                if is_rtl(cx) {
                    line.border_r_0().pr(far)
                } else {
                    line.border_l_0().pl(near)
                }
            }
        })
        .sovra_text(TextRole::Note, cx)
        .text_color(t.text_secondary)
        .children(edge.map(|colour| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .w(t.cockpit.edge)
                .bg(colour)
                .map(|edge| {
                    if is_rtl(cx) {
                        edge.right_0()
                    } else {
                        edge.left_0()
                    }
                })
        }))
        .child(mark)
        .map(|line| match fit {
            LineWords::Beside => {
                line.child(div().flex_1().min_w_0().whitespace_normal().child(words))
            }
            LineWords::Roomy => line.flex_wrap().child(
                div()
                    .flex_1()
                    .min_w(ASKING_WORDS)
                    .max_w_full()
                    .whitespace_normal()
                    .child(words),
            ),
            LineWords::Cut => line.child(div().flex_1().min_w_0().truncate().child(words)),
        })
}

/// A button of the decision card, with the key that does the same at its end
/// when it has one: "Allow once `A`". Give it its accessible name; the key is
/// not part of it.
pub fn card_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    key: Option<(&'static str, KeyOn)>,
    cx: &App,
) -> Button {
    let button = super::styles::button(id, label, cx);
    match key {
        Some((key, on)) => button.child(key_cap(key, on, cx)),
        None => button,
    }
}

/// The card's **Deny**: the plain button ground with its words in the danger
/// colour, so it stands apart without being the loudest thing in the row.
pub fn danger_words_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    key: Option<&'static str>,
    cx: &App,
) -> Button {
    let theme = cx.theme();
    card_button(id, label, key.map(|key| (key, KeyOn::Button)), cx)
        .custom(
            ButtonCustomVariant::new(cx)
                .color(theme.button)
                .foreground(theme.danger)
                .hover(theme.button_hover)
                .active(theme.button_active),
        )
        // The toolkit thins a colour of our own at rest, so the ground is given again.
        .bg(theme.button)
}

/// The card's **Stop** for a session that works: solid red with white words.
pub fn stop_button(id: impl Into<ElementId>, label: impl Into<SharedString>, cx: &App) -> Button {
    let ground = tokens(cx).chat.stop_background;
    let ink = cx.theme().primary_foreground;
    card_button(id, label, None, cx)
        .custom(
            ButtonCustomVariant::new(cx)
                .color(ground)
                .foreground(ink)
                .hover(ground.blend(ink.alpha(0.1)))
                .active(ground.blend(ink.alpha(0.18))),
        )
        .bg(ground)
}

#[cfg(test)]
#[path = "cockpit_tests.rs"]
mod tests;
