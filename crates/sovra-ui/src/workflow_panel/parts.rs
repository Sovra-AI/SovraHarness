//! Small pieces the Workflows page and the Workflow pane both draw with: a
//! line of words read out by its own name, a heading, and a word in a tag.

use std::borrow::Cow;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon,
    button::{Button, ButtonVariants as _},
    h_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled,
    TestSupportExt as _, Window, div,
};

use sovra_core::workflow_runs::{RunAsked, RunRefusal, WhyNot};

use super::words::visible;
use crate::design::{self, SovraStyled as _, TextRole};

/// Whether workflows stay stopped because what Sovra kept of the stop cannot
/// be read any more. The person may let them run all the same, by a press of
/// its own after reading why.
pub(crate) fn cannot_read_the_stop(refusal: &RunRefusal) -> bool {
    refusal.asked == RunAsked::ResumeEverything && refusal.kind == WhyNot::Confirm
}

/// **Let workflows run again**, on the Workflows page and in a workflow.
/// `going` while the press is on its way.
pub(crate) fn run_again(id: &'static str, going: bool, cx: &App) -> Button {
    let words = if going {
        "Letting them run…"
    } else {
        "Let workflows run again"
    };
    wrapping(id, words, words, cx)
        .px(design::tokens(cx).space.medium)
        .flex_shrink_0()
}

/// The second press after such a refusal.
pub(crate) fn run_without_the_stop(id: &'static str, cx: &App) -> Button {
    let name = "Let workflows run again, although this stop cannot be read";
    wrapping(id, "Let them run again anyway", name, cx).px(design::tokens(cx).space.medium)
}

/// What a button does, for a press of its own. The second press of a double
/// click was meant for what lay there before, so it does nothing.
pub(crate) fn pressed_once(
    does: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    move |event, window, cx| {
        if event.click_count() == 1 {
            does(event, window, cx);
        }
    }
}

/// The two answers to the last question before a workflow is deleted for good.
///
/// **Keep it** takes the place **Delete** had and the yes stands behind it, so
/// a hand that presses the same place again deletes nothing. After a double
/// click on Delete the question stays on the screen, to be read. `called` is
/// the name of the workflow, where more than one is in sight.
pub(crate) fn keep_or_delete(
    keep: impl Into<ElementId>,
    yes: impl Into<ElementId>,
    called: Option<&str>,
    keeps: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    deletes: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> [AnyElement; 2] {
    // Each name starts with the words on the button, for a person who says them.
    let name = |words: &str| match called {
        Some(called) => format!("{words}: {}", shown(called.to_owned())),
        None => words.to_owned(),
    };
    [
        design::button(keep, KEEP, cx)
            .accessibility_label(name(KEEP))
            .on_click(pressed_once(keeps))
            .map(design::in_sight)
            .into_any_element(),
        design::button(yes, YES, cx)
            .danger()
            .accessibility_label(name(YES))
            .on_click(pressed_once(deletes))
            .map(design::in_sight)
            .into_any_element(),
    ]
}

const KEEP: &str = "Keep it";
const YES: &str = "Yes, delete it";

/// A button whose words go on to a second line where one line has no room, so
/// that none of them is cut off in a small window with large text.
pub(crate) fn wrapping(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    name: impl Into<SharedString>,
    cx: &App,
) -> Button {
    design::button(id, "", cx)
        .h_auto()
        .py(design::tokens(cx).space.compact)
        .accessibility_label(name)
        .child(design::whole_words(shown(label)).text_center())
}

/// How much sooner what scrolls gives way than what has buttons that stay in sight.
pub(crate) const SOONER: f32 = 1000.;

/// Words that scroll, over what stays in sight under them. They are the first to give way,
/// down to one line. `more` lies over their end while they go on below it.
pub(crate) fn over_buttons(
    words: impl IntoElement,
    more: Option<impl IntoElement>,
    cx: &App,
) -> Div {
    div()
        .relative()
        .w_full()
        .min_w_0()
        .min_h(design::tokens(cx).board.words_least)
        .flex_shrink(SOONER)
        .flex()
        .flex_col()
        .child(words)
        .children(more.map(|more| div().absolute().right_0().bottom_0().child(more)))
}

/// Leads down words that go on. It is no stop of the keyboard, which reads on in the words.
pub(crate) fn read_on(
    id: impl Into<ElementId>,
    name: &'static str,
    press: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Button {
    let t = design::tokens(cx);
    let b = &t.board;
    design::filling_button(
        id,
        IconName::ChevronDown,
        (b.raise, t.text_secondary),
        b.read_on,
        cx,
    )
    .accessibility_label(name)
    .tooltip(name)
    .tab_stop(false)
    .border_1()
    .border_color(b.line)
    .shadow(b.card_shadow.clone())
    .on_click(press)
}

/// How loud a line of words is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tone {
    /// What the person came to read.
    Plain,
    /// Beside the point: an explanation, a time, "Saved".
    Quiet,
}

/// `text` as one block with nothing in it hidden ([`visible`]). Every line
/// of words in this file goes through it, since any of them may hold a name,
/// a question or a message a workflow brought with it.
pub(crate) fn shown(text: impl Into<SharedString>) -> SharedString {
    let text = text.into();
    match visible(&text) {
        Cow::Borrowed(_) => text.clone(),
        Cow::Owned(changed) => SharedString::from(changed),
    }
}

/// A paragraph a screen reader and a paired phone read by its own name. It
/// wraps inside whatever holds it and never runs past its edge.
pub(crate) fn words(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    role: Role,
    size: TextRole,
    tone: Tone,
    cx: &App,
) -> Div {
    let t = design::tokens(cx);
    let text = shown(text);
    div()
        .w_full()
        .min_w_0()
        .whitespace_normal()
        .sovra_text(size, cx)
        .text_color(match tone {
            Tone::Plain => cx.theme().foreground,
            Tone::Quiet => t.text_secondary,
        })
        .child(
            design::paragraph(text.clone())
                .id(id)
                .test_support()
                .role(role)
                .aria_label(text),
        )
}

/// The same, read out when it appears: something that happened by itself.
pub(crate) fn said(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    role: Role,
    tone: Tone,
    cx: &App,
) -> Div {
    let t = design::tokens(cx);
    let text = shown(text);
    div()
        .w_full()
        .min_w_0()
        .whitespace_normal()
        .sovra_text(TextRole::Body, cx)
        .text_color(match tone {
            Tone::Plain => cx.theme().foreground,
            Tone::Quiet => t.text_secondary,
        })
        .child(design::announced(
            design::paragraph(text.clone())
                .id(id)
                .test_support()
                .role(role)
                .aria_label(text),
        ))
}

/// A heading inside a page or a pane.
pub(crate) fn heading(id: impl Into<ElementId>, text: impl Into<SharedString>, cx: &App) -> Div {
    words(
        id,
        text,
        Role::Heading,
        TextRole::SectionTitle,
        Tone::Plain,
        cx,
    )
}

/// A short word in a small box, beside what it describes: "On", "New",
/// "In use". The word is the meaning; the box only sets it apart.
pub(crate) fn tag(
    id: impl Into<ElementId>,
    word: impl Into<SharedString>,
    strong: bool,
    cx: &App,
) -> AnyElement {
    let t = design::tokens(cx);
    let word = shown(word);
    let tone = if strong {
        t.tiles.categories[0]
    } else {
        t.tiles.neutral
    };
    div()
        .id(id)
        .test_support()
        .role(Role::Label)
        .aria_label(word.clone())
        .flex_shrink_0()
        .px(t.space.small)
        .py(t.space.hair)
        .rounded(t.radius.small)
        .bg(tone.background)
        .text_color(tone.foreground)
        .sovra_text(TextRole::Caption, cx)
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .child(word)
        .into_any_element()
}

/// What kind of thing a marked line is about. Each has its own icon and its
/// own word, so the colour is never the only sign.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sign {
    /// Has to be dealt with before the workflow can run.
    ToFix,
    /// A value nobody has given yet.
    ToFillIn,
    /// Worth knowing, and may be left as it is.
    WorthKnowing,
    /// Something the workflow can do, or can now do.
    CanDo,
}

impl Sign {
    pub(crate) const fn word(self) -> &'static str {
        match self {
            Self::ToFix => "To fix",
            Self::ToFillIn => "To fill in",
            Self::WorthKnowing => "Worth knowing",
            Self::CanDo => "Lets it do more",
        }
    }

    const fn icon(self) -> IconName {
        match self {
            Self::ToFix => IconName::TriangleAlert,
            Self::ToFillIn => IconName::Pencil,
            Self::WorthKnowing => IconName::Info,
            Self::CanDo => IconName::ShieldCheck,
        }
    }
}

/// One line with its sign in front: an icon, then the words. The accessible
/// name starts with the sign's word, so a screen reader says which it is.
pub(crate) fn signed(
    id: impl Into<ElementId>,
    sign: Sign,
    text: impl Into<SharedString>,
    cx: &App,
) -> Div {
    let t = design::tokens(cx);
    let text = shown(text);
    let name = SharedString::from(format!("{}: {text}", sign.word()));
    h_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.small)
        .child(
            Icon::new(sign.icon())
                .size(t.layout.icon_small)
                .flex_shrink_0()
                .text_color(match sign {
                    Sign::ToFix => cx.theme().danger,
                    Sign::ToFillIn => cx.theme().warning,
                    Sign::WorthKnowing | Sign::CanDo => t.text_secondary,
                }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .child(
                    design::paragraph(text)
                        .id(id)
                        .test_support()
                        .role(Role::Note)
                        .aria_label(name),
                ),
        )
}
