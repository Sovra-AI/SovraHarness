//! The rows of the conversation as the drawing has them: the heading with its
//! switch, a reply under its mark and its name, the person's own message as a
//! bubble at the far side, a run of steps on a rail, what happened with a
//! tick, another session in one line, and who is next.
//!
//! Everything of the session in front but a reply's mark starts at the edge a
//! reply's words start at, so the marks stand alone in their column.

use super::*;
use gpui_kit::component::text::TextView;
use gpui_kit::{FontWeight, HighlightStyle, StyledText};

/// Said for the switch as a whole.
const SWITCH: &str = "Whose conversation is shown";

impl CodeView {
    /// "Conversation", whose it is, and the switch between every session and
    /// the one in front.
    pub(super) fn cockpit_talk_head(
        front: &Front,
        only: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let whose = if only {
            rules::only_words(&front.seat)
        } else {
            rules::EVERY_SESSION.to_owned()
        };
        let choice = |id: &'static str, label: String, says: String, alone: bool| {
            let chosen = alone == only;
            // The words are the drawing's 12 at its plain weight, which a
            // button's own label is not.
            design::button(id, "", cx)
                .small()
                .ghost()
                .flex_shrink_0()
                .h(t.cockpit.switch_height)
                .min_h(t.cockpit.switch_height)
                .px(t.cockpit.gap)
                .rounded(t.radius.pill)
                .role(Role::RadioButton)
                .accessibility_label(label.clone())
                .selected(chosen)
                .toggled(chosen)
                .tooltip(says)
                .child(
                    div()
                        .flex_shrink_0()
                        .sovra_text(TextRole::Caption, cx)
                        .child(label),
                )
                .map(|choice| {
                    if chosen {
                        choice
                            .bg(cx.theme().button_active)
                            .text_color(cx.theme().foreground)
                    } else {
                        choice.text_color(t.text_secondary)
                    }
                })
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.cockpit_choose_only(alone, cx);
                }))
        };
        let switch = h_flex()
            .id("code-cockpit-switch")
            .test_support()
            .role(Role::RadioGroup)
            .aria_label(SWITCH)
            .flex_shrink_0()
            .items_center()
            .p(t.space.hair)
            .rounded(t.radius.pill)
            .bg(cx.theme().button)
            .child(choice(
                "code-cockpit-everyone",
                rules::EVERYONE.to_owned(),
                format!("Show {}", rules::EVERY_SESSION),
                false,
            ))
            .child(choice(
                "code-cockpit-only",
                rules::only_label(&front.seat),
                format!("Show {}", rules::only_words(&front.seat)),
                true,
            ));
        h_flex()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .items_center()
            .gap(t.cockpit.gap)
            .child(
                h_flex()
                    .id("code-cockpit-talk")
                    .test_support()
                    .role(Role::Heading)
                    .aria_label(format!("Conversation · {whose}"))
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(t.cockpit.gap)
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(cx.theme().muted_foreground)
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.text_secondary)
                            .child("Conversation"),
                    )
                    .child(div().min_w_0().truncate().child(whose)),
            )
            .child(switch)
            .into_any_element()
    }

    /// Who is next once the session in front is dealt with, over the message box:
    /// "Next: #2 Codex  Asks to run npm test · waiting 1 min". Pressing it
    /// shows that session, as its seat does.
    pub(in crate::code_view::cockpit) fn cockpit_next(
        next: &rules::NextUp,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let words = next.words();
        let (rules::NextUp::Session { item, .. }, Some(who)) = (next, next.who()) else {
            // As high as the line that names someone, so nothing under it
            // moves when the last one who waited is answered.
            return h_flex()
                .id("code-cockpit-next-up")
                .test_support()
                .role(Role::Note)
                .aria_label(words.clone())
                .w_full()
                .min_w_0()
                .min_h(t.cockpit.pill_height)
                .flex_shrink_0()
                .items_center()
                .sovra_text(TextRole::Small, cx)
                .text_color(cx.theme().muted_foreground)
                .child(div().min_w_0().truncate().child(words))
                .into_any_element();
        };
        let Item::Session(id) = item.clone();
        let line = h_flex()
            .min_w_0()
            .items_center()
            .gap(t.space.small)
            .sovra_text(TextRole::Small, cx)
            .text_color(cx.theme().muted_foreground)
            .child(div().flex_shrink_0().child("Next:"))
            .child(
                div()
                    .flex_shrink_0()
                    .max_w(t.cockpit.calm_name_width)
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.text_secondary)
                    .child(who.clone()),
            )
            .child(div().min_w_0().truncate().child(words.clone()));
        h_flex()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .child(
                design::button("code-cockpit-next-up", "", cx)
                    .small()
                    .ghost()
                    .h_auto()
                    .min_h(t.cockpit.pill_height)
                    .flex_shrink(1.)
                    .px(t.space.compact)
                    .rounded(t.radius.small)
                    .accessibility_label(format!("Next: {who}. {words}. Show it"))
                    .tooltip(format!("Show {who}"))
                    .child(line)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.cockpit_show(Some(id.clone()), window, cx);
                    })),
            )
            .into_any_element()
    }

    /// Starts `content` at the edge a reply's words start at: past the column
    /// the marks stand in.
    pub(super) fn cockpit_talk_inset(content: impl IntoElement, cx: &App) -> gpui_kit::Div {
        let t = design::tokens(cx);
        h_flex()
            .w_full()
            .min_w_0()
            .items_start()
            .gap(t.cockpit.inset)
            .child(div().flex_shrink_0().w(t.chat.avatar))
            .child(content)
    }

    /// The words over a message: who, where and when. `strong` of them, from
    /// the start, stand out.
    fn cockpit_talk_caption(key: usize, words: String, strong: usize, cx: &App) -> AnyElement {
        let t = design::tokens(cx);
        let name = HighlightStyle {
            color: Some(t.text_secondary),
            font_weight: Some(FontWeight::SEMIBOLD),
            ..HighlightStyle::default()
        };
        let says = SharedString::from(words);
        div()
            .id(SharedString::from(format!("code-cockpit-caption-{key}")))
            .test_support()
            .role(Role::Note)
            .aria_label(says.clone())
            .max_w_full()
            .min_w_0()
            .whitespace_normal()
            .sovra_text(TextRole::Fine, cx)
            .text_color(cx.theme().muted_foreground)
            .child(StyledText::new(says).with_highlights([(0..strong, name)]))
            .into_any_element()
    }

    /// What was written, as the Markdown it is: selectable, and as wide as the
    /// room it is given.
    fn cockpit_talk_words(line: &TailLine) -> TextView {
        TextView::markdown(("code-agent-line", line.key), line.text.clone())
            .selectable(true)
            .scrollable(false)
    }

    pub(super) fn cockpit_talk_row(front: &Front, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        match row {
            Row::Line {
                line,
                you,
                clipped,
                at,
            } => {
                let told = match (line.kind, *you) {
                    (TailKind::Message, true) => {
                        Self::cockpit_talk_yours(front, line, at.as_ref(), cx)
                    }
                    (TailKind::Reply | TailKind::Question { .. }, _) => {
                        Self::cockpit_talk_reply(front, line, at.as_ref(), cx)
                    }
                    // What another session wrote to this one says who wrote it
                    // in its own first words.
                    (TailKind::Message, false) => Self::cockpit_talk_inset(
                        div()
                            .flex_1()
                            .min_w_0()
                            .sovra_text(TextRole::Reply, cx)
                            .child(Self::cockpit_talk_words(line)),
                        cx,
                    )
                    .my(t.cockpit.gap_small)
                    .into_any_element(),
                    (TailKind::Note { error }, _) => Self::cockpit_talk_event(line, error, cx),
                    (TailKind::Step(state), _) => Self::cockpit_talk_rail(
                        div()
                            .w_full()
                            .min_w_0()
                            .py(t.space.compact)
                            .when(state == StepState::Failed, |step| {
                                step.text_color(cx.theme().danger)
                            })
                            .child(Self::cockpit_talk_words(line)),
                        cx,
                    ),
                };
                if !clipped {
                    return told;
                }
                // What names a way on is the way on: the rest of a long reply
                // is one press from the line that says it is cut.
                let id = front.id.clone();
                let way = design::button(
                    format!("code-cockpit-clipped-{}", line.key),
                    texts::CLIPPED,
                    cx,
                )
                .small()
                .ghost()
                .accessibility_label(format!(
                    "{}. It opens the full conversation of {}",
                    texts::CLIPPED,
                    front.name
                ))
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.open_agent(&id, cx);
                }));
                let way = if *you {
                    h_flex().w_full().min_w_0().justify_end().child(way)
                } else {
                    Self::cockpit_talk_inset(way, cx)
                };
                v_flex()
                    .w_full()
                    .min_w_0()
                    .child(told)
                    .child(way)
                    .into_any_element()
            }
            Row::Steps {
                first,
                words,
                steps,
            } => Self::cockpit_talk_steps(front, *first, words, steps.as_deref(), cx),
            Row::Above => Self::cockpit_talk_inset(
                h_flex()
                    .id("code-cockpit-talk-above")
                    .test_support()
                    .role(Role::Note)
                    .aria_label(texts::WAITING_ABOVE)
                    .flex_1()
                    .min_w_0()
                    .min_h(t.cockpit.pill_height)
                    .items_center()
                    .gap(t.space.small)
                    .sovra_text(TextRole::Small, cx)
                    .text_color(t.text_secondary)
                    .child(design::state_mark(design::Standing::Needs))
                    .child(div().min_w_0().child(texts::WAITING_ABOVE)),
                cx,
            )
            .into_any_element(),
            Row::Other {
                session,
                seq,
                engine,
                who,
                name,
                line,
                at,
            } => {
                let id = session.clone();
                let says = match at {
                    Some(at) => format!("{who}: {line}. {at}. Show {name}"),
                    None => format!("{who}: {line}. Show {name}"),
                };
                let body = h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap(t.space.small)
                    .sovra_text(TextRole::Small, cx)
                    .text_color(cx.theme().muted_foreground)
                    .child(design::avatar(
                        SharedString::from(format!("code-cockpit-row-mark-{session}-{seq}")),
                        engine.as_deref(),
                        design::AvatarSize::Line,
                    ))
                    .child(
                        div()
                            .flex_shrink_0()
                            .max_w(t.cockpit.calm_name_width)
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.text_secondary)
                            .child(who.clone()),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(line.clone()))
                    .children(at.clone().map(|at| {
                        div()
                            .flex_shrink_0()
                            .sovra_text(TextRole::Fine, cx)
                            .child(at)
                    }));
                design::button(format!("code-cockpit-row-{session}-{seq}"), "", cx)
                    .small()
                    .ghost()
                    .h_auto()
                    .min_h(t.cockpit.talk_row)
                    .w_full()
                    .pl(t.space.compact)
                    .pr(t.space.small)
                    .rounded(t.radius.small)
                    .accessibility_label(says)
                    .tooltip(format!("Show {name}"))
                    .child(body)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.cockpit_show(Some(id.clone()), window, cx);
                    }))
                    .into_any_element()
            }
            Row::Divider(words) => h_flex()
                .id("code-cockpit-earlier")
                .test_support()
                .role(Role::Note)
                .aria_label(*words)
                .w_full()
                .min_w_0()
                .items_center()
                .gap(t.cockpit.gap)
                .py(t.space.compact)
                .px(t.space.compact)
                .sovra_text(TextRole::Caption, cx)
                .text_color(cx.theme().muted_foreground)
                .child(div().flex_shrink_0().max_w_full().child(*words))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h(t.layout.hairline)
                        .bg(cx.theme().border),
                )
                .into_any_element(),
        }
    }

    /// What the session in front wrote: its mark, then its name, where it works
    /// and when over its words.
    fn cockpit_talk_reply(
        front: &Front,
        line: &TailLine,
        at: Option<&SharedString>,
        cx: &App,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let seat = &front.seat;
        let mut words = format!("{} · {}", seat.who, seat.place);
        if let Some(at) = at {
            words = format!("{words} · {at}");
        }
        h_flex()
            .w_full()
            .min_w_0()
            .items_start()
            .gap(t.cockpit.inset)
            .my(t.cockpit.gap_small)
            .child(
                // The mark stands beside the words, under the line of the name.
                div()
                    .flex_shrink_0()
                    .pt(t.space.medium)
                    .child(design::avatar(
                        SharedString::from(format!("code-cockpit-mark-{}", line.key)),
                        seat.engine.as_deref(),
                        design::AvatarSize::Reply,
                    )),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .items_start()
                    .gap(t.space.hair)
                    .child(Self::cockpit_talk_caption(
                        line.key,
                        words,
                        seat.who.len(),
                        cx,
                    ))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .sovra_text(TextRole::Reply, cx)
                            .text_color(cx.theme().foreground)
                            .child(Self::cockpit_talk_words(line)),
                    ),
            )
            .into_any_element()
    }

    /// What the person told the session in front: a bubble at the far side,
    /// no wider than a message is read at, under who it was for and when.
    fn cockpit_talk_yours(
        front: &Front,
        line: &TailLine,
        at: Option<&SharedString>,
        cx: &App,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let chat = &t.chat;
        let mut words = format!("You to {}", front.seat.tag());
        if let Some(at) = at {
            words = format!("{words} · {at}");
        }
        h_flex()
            .w_full()
            .min_w_0()
            .justify_end()
            .my(t.cockpit.gap_small)
            .child(
                v_flex()
                    .min_w_0()
                    .max_w(t.cockpit.bubble_width)
                    .items_end()
                    .gap(t.space.hair)
                    .child(Self::cockpit_talk_caption(line.key, words, 0, cx))
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "code-cockpit-bubble-{}",
                                line.key
                            )))
                            .test_support()
                            .max_w_full()
                            .min_w_0()
                            .px(t.space.medium)
                            .py(t.cockpit.inset_seat)
                            .bg(chat.user_bubble)
                            .rounded_tl(chat.user_bubble_radius)
                            .rounded_tr(chat.user_bubble_radius)
                            .rounded_bl(chat.user_bubble_radius)
                            .rounded_br(chat.user_bubble_tail_radius)
                            .sovra_text(TextRole::Body, cx)
                            .text_color(chat.user_bubble_foreground)
                            .child(Self::cockpit_talk_words(line)),
                    ),
            )
            .into_any_element()
    }

    /// Something that happened, said by Sovra: a tick before it, or the sign
    /// of a problem before one, whose words say so too.
    fn cockpit_talk_event(line: &TailLine, error: bool, cx: &App) -> AnyElement {
        let t = design::tokens(cx);
        let done = t.tiles.categories[2];
        let stuck = t.cockpit.tones.stuck;
        let (ground, ink, sign, colour) = if error {
            (
                stuck.ground,
                stuck.ink,
                IconName::TriangleAlert,
                cx.theme().danger,
            )
        } else {
            (
                done.background,
                done.foreground,
                IconName::Check,
                t.text_secondary,
            )
        };
        Self::cockpit_talk_inset(
            h_flex()
                .flex_1()
                .min_w_0()
                .min_h(t.cockpit.pill_height)
                .items_center()
                .gap(t.space.small)
                .sovra_text(TextRole::Small, cx)
                .text_color(colour)
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .size(t.layout.badge_size)
                        .items_center()
                        .justify_center()
                        .rounded(t.radius.pill)
                        .bg(ground)
                        .text_color(ink)
                        .child(Icon::new(sign).size(t.cockpit.gap)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Self::cockpit_talk_words(line)),
                ),
            cx,
        )
        .into_any_element()
    }

    /// The rail steps stand on: a line down the column of the marks, and the
    /// steps beside it at the edge a reply's words start at.
    fn cockpit_talk_rail(steps: impl IntoElement, cx: &App) -> AnyElement {
        let t = design::tokens(cx);
        Self::cockpit_talk_inset(
            v_flex()
                .flex_1()
                .min_w_0()
                .items_start()
                .pl(t.cockpit.inset)
                .border_l_2()
                .border_color(cx.theme().border)
                .sovra_text(TextRole::Small, cx)
                .text_color(t.text_secondary)
                .child(steps),
            cx,
        )
        .into_any_element()
    }

    /// A run of steps that are over: "**Took 11 steps** · last: Ran npm test",
    /// which opens in place to one line per step.
    fn cockpit_talk_steps(
        front: &Front,
        first: usize,
        words: &str,
        steps: Option<&[(SharedString, bool)]>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let open = steps.is_some();
        // "Took 11 steps", then what the last one was.
        let (title, last) = words.split_once(" · ").unwrap_or((words, ""));
        let id = front.id.clone();
        let fold = design::button(format!("code-cockpit-steps-{first}"), "", cx)
            .small()
            .ghost()
            .h_auto()
            .min_h(t.cockpit.fold_height)
            .max_w_full()
            .px(t.space.compact)
            .rounded(t.radius.small)
            .icon(if open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })
            .accessibility_label(format!(
                "{words}. {}",
                if open {
                    "Hide the steps"
                } else {
                    "Show the steps"
                }
            ))
            .toggled(open)
            .child(
                h_flex()
                    .min_w_0()
                    .items_center()
                    .gap(t.space.snug)
                    .sovra_text(TextRole::Small, cx)
                    .text_color(t.text_secondary)
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(cx.theme().foreground)
                            .child(title.to_owned()),
                    )
                    // Open, the steps themselves say what the last one was.
                    .children(
                        (!open && !last.is_empty())
                            .then(|| div().min_w_0().truncate().child(format!("· {last}"))),
                    ),
            )
            .on_click(cx.listener(move |view, _, _, cx| {
                view.cockpit_toggle_steps(&id, first, cx);
            }));
        let list = steps.map(|steps| {
            v_flex()
                .id(SharedString::from(format!(
                    "code-cockpit-steps-open-{first}"
                )))
                .test_support()
                .role(Role::List)
                .aria_label(format!("The steps: {}", steps.len()))
                .w_full()
                .min_w_0()
                .pl(t.space.compact)
                .children(steps.iter().map(|(step, failed)| {
                    div()
                        .w_full()
                        .min_w_0()
                        .py(t.space.hair)
                        .when(*failed, |line| line.text_color(cx.theme().danger))
                        .child(step.clone())
                }))
        });
        Self::cockpit_talk_rail(
            v_flex()
                .w_full()
                .min_w_0()
                .items_start()
                .child(fold)
                .children(list),
            cx,
        )
    }
}
