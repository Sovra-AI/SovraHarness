//! Small styling recipes; GPUI retains ownership of control behaviour and accessibility.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    h_flex,
};
use gpui_kit::{
    AnyElement, AnyView, App, Div, ElementId, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, ListState, ParentElement as _, Pixels, Rems, ScrollHandle, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled, Svg, TestSupportExt as _, Window, canvas, div, fill,
    linear_color_stop, linear_gradient, prelude::FluentBuilder as _, px, relative, rems, svg,
};

use super::tokens;

/// How wide the library draws a switch. It is in pixels there as well, and
/// does not follow the text size.
const SWITCH: Pixels = px(36.);

#[derive(Debug, Clone, Copy)]
pub enum Surface {
    Canvas,
    Chrome,
    Glass,
    Subtle,
    Matte,
    Elevated,
    UserBubble,
    HeroBanner,
    NavActive,
}

impl Surface {
    /// The colour of this surface, for something that stands on it and has to
    /// take its tone: the halo round a badge, the end of a fade.
    #[must_use]
    pub fn ground(self, cx: &App) -> Hsla {
        let t = tokens(cx);
        match self {
            Self::Canvas => t.canvas,
            Self::Chrome => t.chrome,
            Self::Glass => t.glass,
            Self::Subtle => t.subtle,
            Self::Matte => t.matte,
            Self::Elevated => t.elevated,
            Self::UserBubble => t.user_bubble_background,
            Self::HeroBanner => t.hero_banner_background,
            Self::NavActive => t.nav_active_background,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum TextRole {
    Display,
    PageTitle,
    SectionTitle,
    Body,
    /// Assistant replies: `SovraSRX`'s 16px / 1.75 chat paragraphs.
    Reading,
    Caption,
    /// What a page is about, over its one field.
    Hero,
    /// What Sovra itself says in an empty chat.
    Speech,
    /// The name of the one thing a pane is about.
    Title,
    /// The name of a step, of a workflow in a list and of a choice.
    Item,
    /// The line under a name.
    Detail,
    /// The Cockpit's smallest words: a seat's second and third line, a caption
    /// over a reply, a time, the key bar. 11.5px in the drawing.
    Fine,
    /// The Cockpit's small words: a seat's name, a label, a chip, a one-line row
    /// of the conversation. 12.5px.
    Small,
    /// A sentence beside something else on the Cockpit: why Sovra asks, a status
    /// line, a file's path. 13px.
    Note,
    /// What a session said, in the Cockpit's conversation. 15px / 1.6.
    Reply,
}

/// Shared appearance only: does not install click/focus handlers on a plain div.
pub trait SovraStyled: Styled + Sized {
    #[must_use]
    fn sovra_surface(self, surface: Surface, cx: &App) -> Self {
        let t = tokens(cx);
        let background = surface.ground(cx);
        let mut element = self.bg(background).text_color(cx.theme().foreground);
        // A tone tells a surface apart, never an outline. The hairline stays in the
        // layout, unseen, for a page that colours it to say "selected" or "wrong". A
        // colour the page gave before this call stays.
        let calm = match surface {
            Surface::Glass => t.glass_edge,
            _ => unseen(),
        };
        let edge = element.style().border_color.unwrap_or(calm);
        let element = match surface {
            Surface::Canvas | Surface::Chrome | Surface::NavActive => element,
            _ => element.border_1().border_color(edge),
        };
        match surface {
            Surface::Canvas | Surface::Chrome => element,
            Surface::NavActive => element.rounded(t.radius.input),
            Surface::Subtle | Surface::UserBubble | Surface::Matte | Surface::HeroBanner => {
                element.rounded(t.radius.card)
            }
            Surface::Glass => element.rounded(t.radius.card).shadow(vec![t.glass_shadow]),
            Surface::Elevated => element
                .rounded(t.radius.panel)
                .shadow(vec![t.elevated_shadow]),
        }
    }

    #[must_use]
    fn sovra_text(self, role: TextRole, cx: &App) -> Self {
        let (size, leading, weight) = match role {
            TextRole::Display => (2.25, 1.2, FontWeight::SEMIBOLD),
            TextRole::PageTitle => (1.75, 1.2, FontWeight::SEMIBOLD),
            TextRole::SectionTitle => (1.0, 1.4, FontWeight::SEMIBOLD),
            TextRole::Body => (0.875, 1.5, FontWeight::NORMAL),
            TextRole::Reading => (1.0, 1.7, FontWeight::NORMAL),
            TextRole::Caption => (0.75, 1.5, FontWeight::NORMAL),
            TextRole::Hero => (2.0625, 1.2, FontWeight::SEMIBOLD),
            TextRole::Speech => (1.75, 1.28, FontWeight::MEDIUM),
            TextRole::Title => (1.125, 1.35, FontWeight::SEMIBOLD),
            TextRole::Item => (1.0, 1.35, FontWeight::MEDIUM),
            TextRole::Detail => (0.84375, 1.45, FontWeight::NORMAL),
            TextRole::Fine => (0.71875, 1.3, FontWeight::NORMAL),
            TextRole::Small => (0.78125, 1.45, FontWeight::NORMAL),
            TextRole::Note => (0.8125, 1.5, FontWeight::NORMAL),
            TextRole::Reply => (0.9375, 1.6, FontWeight::NORMAL),
        };
        self.font_family(cx.theme().font_family.clone())
            .text_size(rems(size))
            .line_height(relative(leading))
            .font_weight(weight)
    }
}

impl<T: Styled> SovraStyled for T {}

/// A wrapping row's preferred width. The item may shrink to the pane, so a
/// 200% text size on the minimum window does not force a horizontal overflow.
/// A hard `min_w` of the same token cannot.
pub trait FitsPane: Styled + Sized {
    #[must_use]
    fn prefer_width(self, width: impl Into<gpui_kit::Length>) -> Self {
        self.flex_grow_1()
            .flex_shrink_1()
            .flex_basis(width)
            .min_w_0()
            .max_w_full()
    }
}

impl<T: Styled> FitsPane for T {}

/// Apply Sovra's geometry to a real GPUI button; variants still come from the theme.
pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, cx: &App) -> Button {
    let t = tokens(cx);
    let label = label.into();
    // Native icon buttons have a square width; text-button padding would consume it.
    let horizontal_padding = if label.is_empty() {
        t.space.compact
    } else {
        t.space.medium
    };
    let mut button = Button::new(id);
    if !label.is_empty() {
        button = button.label(label);
    }
    button
        .cursor_pointer()
        .rounded(t.radius.button)
        // The toolkit draws its field outline around a plain button, also under the mouse
        // and while pressed. The tone is enough.
        .border_0()
        .min_h(t.layout.control_height)
        .max_w_full()
        .min_w_0()
        .px(horizontal_padding)
        .font_weight(FontWeight::MEDIUM)
}

/// A toolbar button that shows only its icon when `short`, so the bar keeps to one
/// row. The words stay as its tooltip and accessible name.
pub fn bar_button(
    id: impl Into<ElementId>,
    label: &'static str,
    icon: IconName,
    short: bool,
    cx: &App,
) -> Button {
    let shown = if short { "" } else { label };
    let button = button(id, shown, cx)
        .flex_shrink_0()
        .accessibility_label(label);
    if short {
        button.icon(icon).tooltip(label)
    } else {
        button
    }
}

/// Title-bar controls fit the native chrome even at 200% interface size.
/// Caption typography preserves room for both the label and keyboard focus.
pub fn title_button(id: impl Into<ElementId>, label: impl Into<SharedString>, cx: &App) -> Button {
    button(id, label, cx)
        .min_h_0()
        .h_full()
        .sovra_text(TextRole::Caption, cx)
        .line_height(relative(1.0))
}

/// A row of a menu: its picture and its words, from the start of the line.
pub(crate) fn menu_row(
    id: impl Into<ElementId>,
    icon: Option<IconName>,
    label: impl Into<SharedString>,
    cx: &App,
) -> Button {
    let label = label.into();
    button(id, "", cx)
        .ghost()
        .w_full()
        .accessibility_label(label.clone())
        .child(
            row_line(cx)
                .children(icon.map(|icon| Icon::new(icon).small().flex_shrink_0()))
                .child(div().min_w_0().truncate().child(label)),
        )
}

/// What a button as wide as its menu holds. The toolkit centres it whatever the button asks
/// for, so this is as wide as the button and starts at the start of the line.
pub(crate) fn row_line(cx: &App) -> Div {
    h_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .gap(tokens(cx).space.small)
        .when(super::is_rtl(cx), Styled::flex_row_reverse)
}

/// The colour of an edge that keeps its place in the layout and is not seen.
pub(crate) fn unseen() -> Hsla {
    gpui_kit::transparent_black()
}

/// Fades a list or a page out under a bar, a title or the message box, instead of cutting its
/// words off. Put it after what scrolls in a `relative` pane; presses go through it. It is
/// not there while the page stands at that end, or its first or last line would stay faint.
/// A page knows where it stands only once it is laid out, so this asks when it is painted.
pub fn scroll_edge<S: Scrolls>(end: ScrollEnd, page: &S, cx: &App) -> impl IntoElement + use<S> {
    let t = tokens(cx);
    let page = page.clone();
    let fade = linear_gradient(
        match end {
            ScrollEnd::Top => 180.,
            ScrollEnd::Bottom => 0.,
        },
        linear_color_stop(t.canvas, 0.),
        linear_color_stop(t.canvas.alpha(0.), 1.),
    );
    let edge = canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            if page.goes_on(end) {
                window.paint_quad(fill(bounds, fade));
            }
        },
    )
    .absolute()
    .left_0()
    .right_0()
    .h(t.space.large);
    match end {
        ScrollEnd::Top => edge.top_0(),
        ScrollEnd::Bottom => edge.bottom_0(),
    }
}

/// What [`scroll_edge`] can fade: a `list`, or a page with a `ScrollHandle`.
pub trait Scrolls: Clone + 'static {
    /// Whether there is more of it past this end of what is in sight.
    fn goes_on(&self, end: ScrollEnd) -> bool;
}

impl Scrolls for ListState {
    fn goes_on(&self, end: ScrollEnd) -> bool {
        match end {
            ScrollEnd::Top => {
                let top = self.logical_scroll_top();
                top.item_ix > 0 || top.offset_in_item > px(0.)
            }
            ScrollEnd::Bottom => {
                !self.is_following_tail() && self.is_scrolled_to_end() != Some(true)
            }
        }
    }
}

impl Scrolls for ScrollHandle {
    fn goes_on(&self, end: ScrollEnd) -> bool {
        // A page at its start may stand at minus nothing, which counts as less than nothing.
        let hidden = match end {
            ScrollEnd::Top => -self.offset().y,
            ScrollEnd::Bottom => self.max_offset().y + self.offset().y,
        };
        hidden > px(0.5)
    }
}

/// Which end of a page [`scroll_edge`] fades.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollEnd {
    Top,
    Bottom,
}

/// Full-pane dim scrim for in-page modal dialogs.
///
/// The caller attaches its dismiss handler (backdrop click and Escape key) on
/// the returned scrim and calls `stop_propagation()` on mouse-down/click of the
/// inner dialog panel so clicks inside never dismiss the dialog.
pub fn modal_scrim(
    id: impl Into<ElementId>,
    aria_label: impl Into<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    let t = tokens(cx);
    div()
        .id(id)
        .role(gpui_kit::Role::Dialog)
        .aria_label(aria_label)
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .bottom_0()
        .bg(cx.theme().background.opacity(0.85))
        .flex()
        .items_center()
        .justify_center()
        .p(t.space.large)
}

/// Brand gradient and neutral elevation, keeping GPUI's focus and input handling.
pub fn primary_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    cx: &App,
) -> Button {
    let t = tokens(cx);
    button(id, label, cx)
        .primary()
        .shadow(vec![t.button_shadow])
}

/// A button in the bubble Sovra speaks in: the one to press is filled, the other is words.
pub(crate) fn speech_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    filled: bool,
    cx: &App,
) -> Button {
    let t = tokens(cx);
    if filled {
        solid_button(id, label, t.speech_foreground, t.speech, cx)
    } else {
        solid_button(id, label, t.speech, t.speech_foreground, cx)
    }
}

/// A button that floats over text or a picture. A plain button is a veil, and what is
/// behind it would show through its words.
pub(crate) fn floating_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    cx: &App,
) -> Button {
    let t = tokens(cx);
    solid_button(id, label, t.elevated, cx.theme().foreground, cx).shadow(vec![t.button_shadow])
}

/// A button with a ground of its own in every state.
fn solid_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    ground: Hsla,
    ink: Hsla,
    cx: &App,
) -> Button {
    button(id, label, cx)
        .custom(
            ButtonCustomVariant::new(cx)
                .color(ground)
                .foreground(ink)
                .hover(ground.blend(ink.alpha(0.1)))
                .active(ground.blend(ink.alpha(0.18))),
        )
        // The toolkit thins a colour of our own at rest, so the ground is given again.
        .bg(ground)
}

/// The skills shortcut, drawn as a book in a pill. Callers keep the `/` character
/// in the accessible name; this only replaces the glyph people see.
pub(crate) fn slash_pill(id: SharedString, cx: &App) -> impl IntoElement + use<> {
    let t = tokens(cx);
    h_flex()
        .id(id)
        .test_support()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .size(t.layout.icon_medium)
        .rounded(t.radius.pill)
        .bg(t.subtle)
        .border_1()
        .border_color(t.material_border)
        .child(
            Icon::new(IconName::BookOpen)
                .size(t.space.medium)
                .text_color(cx.theme().foreground),
        )
}

/// Inline text with every `/` drawn as [`slash_pill`]. The spoken sentence stays
/// on the parent label, so a screen reader still hears the shortcut.
///
/// Skill examples do not use this. A web address in an example contains `/`
/// and must stay readable text.
pub(crate) fn text_with_slash_pills(prefix: &str, text: &str, cx: &App) -> Div {
    let t = tokens(cx);
    let mut children: Vec<AnyElement> = Vec::new();
    for (index, piece) in text.split('/').enumerate() {
        if index > 0 {
            children.push(
                slash_pill(
                    SharedString::from(format!("{prefix}-slash-pill-{index}")),
                    cx,
                )
                .into_any_element(),
            );
        }
        if !piece.is_empty() {
            // A long piece wraps in the width there is. Without a width of its
            // own it would run on past the edge.
            children.push(
                div()
                    .min_w_0()
                    .max_w_full()
                    .whitespace_normal()
                    .child(SharedString::from(piece.to_string()))
                    .into_any_element(),
            );
        }
    }
    h_flex()
        .flex_wrap()
        .items_center()
        .min_w_0()
        .gap(t.space.hair)
        .children(children)
}

/// Round icon-only button (composer send/stop). GPUI keeps focus, hover and
/// disabled handling; callers pick the fill from `tokens(cx).chat`.
pub fn round_icon_button(id: impl Into<ElementId>, size: Rems) -> Button {
    Button::new(id)
        .cursor_pointer()
        .rounded_full()
        .size(size)
        .min_h(size)
        .p_0()
}

/// A round button of one sign, which fills with purple under the mouse and while it is
/// pressed. `fill` and `ink` are its colours otherwise.
///
/// The library gives a button with colours of our own one colour for its sign in every
/// state, and grey on that purple cannot be read. So this has a [`sign`] of its own.
pub(crate) fn filling_button(
    id: impl Into<ElementId>,
    icon: IconName,
    (fill, ink): (Hsla, Hsla),
    size: Rems,
    cx: &App,
) -> Button {
    let b = &tokens(cx).board;
    let id = id.into();
    let group = SharedString::from(format!("{id}-sign"));
    round_icon_button(id, size)
        .custom(
            ButtonCustomVariant::new(cx)
                .color(fill)
                .foreground(ink)
                .hover(b.accent_fill)
                .active(b.accent_deep),
        )
        .flex_shrink_0()
        .bg(fill)
        .group(group.clone())
        .child(sign(icon, b.icon, (ink, b.action_ink), group))
}

/// The sign in a part that fills: `ink` as long as the part is quiet, and `lit` while
/// `group`, which is that part, is under the mouse or pressed.
///
/// An `Icon` cannot do this. It takes the colour of the words around it while the window is
/// laid out, and what is under the mouse is only known when it is painted. The fill was right
/// and the sign was not, for one frame, or until the mouse moved where the board had moved
/// under a mouse that rested. This one takes its colour when it is painted, like the fill.
pub(crate) fn sign(
    icon: IconName,
    size: Rems,
    (ink, lit): (Hsla, Hsla),
    group: SharedString,
) -> Stateful<Svg> {
    svg()
        .path(icon.path())
        .id("sign")
        .flex_shrink_0()
        .size(size)
        .text_color(ink)
        .group_hover(group.clone(), |sign| sign.text_color(lit))
        .group_active(group, |sign| sign.text_color(lit))
}

/// The corners of the buttons in a workflow, which follow the text size. The
/// button's own `rounded` takes pixels alone.
pub(crate) fn with_soft_corners(button: Button, cx: &App) -> Button {
    Styled::rounded(button, tokens(cx).board.action_radius)
}

/// A small button of one icon that stays out of the way until it is wanted.
/// `name` is what it does, for its tooltip and a screen reader.
pub fn quiet_icon_button(
    id: impl Into<ElementId>,
    icon: IconName,
    name: impl Into<SharedString>,
    cx: &App,
) -> Button {
    let b = tokens(cx).board;
    let name = name.into();
    with_soft_corners(Button::new(id), cx)
        .ghost()
        .cursor_pointer()
        .icon(icon)
        .size(b.action)
        .min_h(b.action)
        .p_0()
        .text_color(tokens(cx).text_secondary)
        .accessibility_label(name.clone())
        .tooltip(name)
}

/// The one press that matters most where it stands: **Run**, **Answer**, send.
pub fn action_button(id: impl Into<ElementId>, label: impl Into<SharedString>, cx: &App) -> Button {
    let t = tokens(cx);
    let b = &t.board;
    with_soft_corners(button(id, label, cx), cx)
        .primary()
        .min_h(b.action)
        .bg(b.action_fill)
        .text_color(b.action_ink)
        .shadow(b.action_shadow.clone())
}

/// A press beside one of those, which stays quiet: **Stop**, **Undo**.
pub fn calm_button(id: impl Into<ElementId>, label: impl Into<SharedString>, cx: &App) -> Button {
    let t = tokens(cx);
    let b = &t.board;
    with_soft_corners(button(id, label, cx), cx)
        .ghost()
        .min_h(b.action)
        .bg(b.hover)
        .text_color(cx.theme().foreground)
}

/// `button` while it `rests`: it cannot be pressed yet, or any more, and looks
/// so. Our own fill lies over the look the library has for that, so without
/// this a button that does nothing asks to be pressed.
pub(crate) fn resting(button: Button, rests: bool, cx: &App) -> Button {
    button.disabled(rests).when(rests, |button| {
        button
            .shadow(Vec::new())
            .opacity(tokens(cx).board.rests)
            .cursor_not_allowed()
    })
}

/// What stands under the words of a switch, and starts where they do.
pub(crate) fn under_switch(what: impl IntoElement) -> Div {
    h_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap_2()
        .child(div().flex_shrink_0().w(SWITCH))
        .child(div().flex_1().min_w_0().child(what))
}

/// A press among small words: "See all 5", "Details". It has no box of its own.
pub fn text_button(id: impl Into<ElementId>, words: impl Into<SharedString>, cx: &App) -> Button {
    let t = tokens(cx);
    // The button's own `rounded` takes pixels alone, and these are to follow
    // the text size.
    let words = words.into();
    let mut button = Button::new(id);
    if !words.is_empty() {
        button = button.label(words);
    }
    Styled::rounded(button, t.board.chip_radius)
        .ghost()
        .cursor_pointer()
        .h_auto()
        .max_w_full()
        .min_w_0()
        .py(t.space.hair)
        .px(t.space.compact)
        .mx(-t.space.compact)
        .sovra_text(TextRole::Detail, cx)
        .text_color(cx.theme().link)
}

/// A quiet press with a small picture before its words, after them, or both:
/// "Remove", "More". What it is called can be said in more words than it shows.
pub(crate) fn quiet_button(
    id: impl Into<ElementId>,
    before: Option<IconName>,
    words: impl Into<SharedString>,
    after: Option<IconName>,
    cx: &App,
) -> Button {
    let t = tokens(cx);
    let words = words.into();
    let small = |icon: IconName| Icon::new(icon).size(t.board.icon_small).flex_shrink_0();
    Styled::rounded(Button::new(id), t.board.chip_radius)
        .ghost()
        .cursor_pointer()
        .h_auto()
        .max_w_full()
        .min_w_0()
        .justify_start()
        .py(t.space.hair)
        .px(t.space.compact)
        .mx(-t.space.compact)
        .sovra_text(TextRole::Detail, cx)
        .text_color(t.text_secondary)
        .accessibility_label(words.clone())
        .child(
            h_flex()
                .min_w_0()
                .items_center()
                .gap(t.space.compact)
                .children(before.map(small))
                .child(whole_words(words).text_left())
                .children(after.map(small)),
        )
}

/// The words on a button, which go on to a second line where one has no room. A single
/// word never does: it would be broken in the middle.
pub(crate) fn whole_words(words: SharedString) -> Div {
    let one = !words.trim().contains(char::is_whitespace);
    div()
        .map(|label| {
            if one {
                label.flex_shrink_0().whitespace_nowrap()
            } else {
                label.min_w_0().whitespace_normal()
            }
        })
        .child(words)
}

/// What a small sign without words says while the pointer rests on it.
pub(crate) fn says(
    words: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let words = words.into();
    move |window, cx| gpui_kit::component::tooltip::Tooltip::new(words.clone()).build(window, cx)
}

/// `SovraSRX` chat Markdown: 16px reading text with roomy paragraphs, compact
/// headings (1.15 / 1.05 / 0.95rem) and rounded code blocks that scroll sideways
/// instead of widening the reading column.
pub fn markdown_style(cx: &App) -> gpui_kit::component::text::TextViewStyle {
    let t = tokens(cx);
    let root = cx.theme().font_size;
    let mut code = gpui_kit::StyleRefinement::default();
    code.overflow.x = Some(gpui_kit::Overflow::Scroll);
    let code = code.rounded(t.chat.code_radius);
    let mut table = gpui_kit::StyleRefinement::default();
    table.overflow.x = Some(gpui_kit::Overflow::Scroll);
    gpui_kit::component::text::TextViewStyle::default()
        .paragraph_gap(rems(1.0))
        // Relative to the reading size (1rem), not the component's 14px heading
        // base; resolved from the live root so headings follow the interface scale.
        .heading_font_size(move |level, _| match level {
            1 => root * 1.15,
            2 => root * 1.05,
            _ => root * 0.95,
        })
        .code_block(code)
        .table(table)
}

/// Marks a message that appears on its own so a screen reader says it.
///
/// A screen reader only speaks what the keyboard lands on unless a message is
/// marked as one to announce. The element needs an id and a role.
pub(crate) fn announced<E: gpui_kit::StatefulInteractiveElement>(message: E) -> E {
    message.a11y_synthetic_children(|node| {
        node.parent_node()
            .set_live(gpui_kit::accesskit::Live::Polite);
    })
}

/// A shared title rhythm for workspace pages; actions sit beside this at wide sizes.
pub fn page_header(
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    cx: &App,
) -> Div {
    let t = tokens(cx);
    let (title, description) = (title.into(), description.into());
    let mut header = div()
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .max_w_full()
        .gap(t.space.small);
    if super::is_rtl(cx) {
        header = header.text_right();
    }
    header
        .child(
            div()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::PageTitle, cx)
                // Text with no role is not read out by a screen reader.
                .child(
                    super::paragraph(title.clone())
                        .role(gpui_kit::Role::Heading)
                        .aria_label(title)
                        .id("page-title"),
                ),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .text_color(t.text_secondary)
                .child(
                    super::paragraph(description.clone())
                        .role(gpui_kit::Role::Note)
                        .aria_label(description)
                        .id("page-description"),
                ),
        )
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::{Root, v_flex};
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AppContext as _, Context, IntoElement, Render, Window, px, size};
    use sovra_core::models::InterfaceScale;
    use sovra_runtime::Client;

    use super::*;

    const LONG: &str = "Build a workflow by hand, try it and see what each step would do, then \
                        turn it on and run it whenever you like. Say /workflow to start.";

    struct Narrow;

    impl Render for Narrow {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().w(px(300.)).child(
                div()
                    .id("narrow")
                    .test_support()
                    .w_full()
                    .sovra_text(TextRole::Body, cx)
                    .child(text_with_slash_pills("narrow", LONG, cx)),
            )
        }
    }

    #[gpui_kit::test]
    fn a_long_text_with_a_shortcut_wraps_in_the_width_there_is(cx: &mut gpui_kit::TestAppContext) {
        let (client, _, _) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let window = cx.open_window(size(px(600.), px(400.)), |window, cx| {
            let view = cx.new(|_| Narrow);
            Root::new(view, window, cx)
        });
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            // One line would be cut off at the edge of the box.
            let height = window.find("narrow").bounds().size.height;
            assert!(height > px(80.), "{height:?}");
        })
        .expect("the window is open");
    }

    /// Seen in the real window: "Remov", and under it "e". However little room a button
    /// is given, its word stays whole.
    #[gpui_kit::test]
    fn no_button_breaks_a_word(cx: &mut gpui_kit::TestAppContext) {
        struct Places;

        impl Render for Places {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let button =
                    |id: &'static str| quiet_button(id, Some(IconName::Trash), "Remove", None, cx);
                v_flex()
                    .items_start()
                    .child(h_flex().w_full().child(button("free")))
                    .child(div().w(px(20.)).child(button("tight")))
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .child(div().child(button("beside")))
                            .child("More"),
                    )
            }
        }

        let (client, _, _) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        for percent in [75, 90, 100, 150, 200] {
            cx.update(|cx| {
                super::super::set_interface_scale(InterfaceScale::from_percent(percent), cx);
            });
            let window = cx.open_window(size(px(600.), px(400.)), |window, cx| {
                let view = cx.new(|_| Places);
                Root::new(view, window, cx)
            });
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                let height = |id: &'static str| window.find(id).bounds().size.height;
                assert_eq!(height("tight"), height("free"), "at {percent}%");
                assert_eq!(height("beside"), height("free"), "at {percent}%");
            })
            .expect("the window is open");
        }
    }

    #[gpui_kit::test]
    fn a_page_goes_on_where_there_is_more_of_it(cx: &mut gpui_kit::TestAppContext) {
        struct Page(ScrollHandle, Pixels);
        impl Render for Page {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                div()
                    .relative()
                    .size_full()
                    .child(
                        div()
                            .id("page")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.0)
                            .child(div().h(self.1)),
                    )
                    .child(scroll_edge(ScrollEnd::Top, &self.0, cx))
                    .child(scroll_edge(ScrollEnd::Bottom, &self.0, cx))
            }
        }
        let (client, _, _) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        // How long the page is, how far it is scrolled, and at which ends it goes on.
        for (length, scrolled, top, bottom) in [
            (300., 0., false, false),
            (1000., 0., false, true),
            (1000., 200., true, true),
            (1000., 5000., true, false),
        ] {
            let handle = ScrollHandle::new();
            let page = handle.clone();
            let window = cx.open_window(size(px(600.), px(400.)), |window, cx| {
                let view = cx.new(|_| Page(page, px(length)));
                Root::new(view, window, cx)
            });
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                handle.set_offset(gpui_kit::point(px(0.), px(-scrolled)));
                window.refresh();
                window.render_frame(cx);
            })
            .expect("the window is open");
            let goes_on = [ScrollEnd::Top, ScrollEnd::Bottom].map(|end| handle.goes_on(end));
            assert_eq!(goes_on, [top, bottom], "{length} long, at {scrolled}");
        }
    }

    /// Seen in a picture: **Build it** glowed while the line above it said that
    /// it waits. A person presses that, and nothing happens.
    #[gpui_kit::test]
    fn a_button_that_cannot_be_pressed_does_not_look_like_one_that_can(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        let (client, _, _) = Client::loopback();
        cx.update(|cx| {
            crate::init(client, cx);
            for make in [action_button, calm_button] {
                let looks = |rests: bool| {
                    let mut button = resting(make("one", "Build it", cx), rests, cx);
                    let style = button.style();
                    (style.opacity, style.box_shadow.clone())
                };
                let (seen, shadow) = looks(true);
                assert!(seen.is_some_and(|seen| seen < 0.7), "{seen:?}");
                assert_eq!(shadow.as_deref(), Some(&[][..]));
                assert_eq!(looks(false).0, None);
            }
        });
    }
}
