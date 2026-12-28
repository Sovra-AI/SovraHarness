//! What a step gave in a run, under its card: an answer in a few words, a
//! small table, or a sentence that says why it did not work.
//!
//! All of it is laid out by `sovra_core::workflows::gave`. What another app
//! wrote is shown as plain text: nothing in it can be pressed.

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, Div, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Rems, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, div, relative,
};
use sovra_core::shown_words::visible_lines;
use sovra_core::workflows::{Card, Gave, StepId, StepState};

use super::{BoardView, named};
use crate::design::{self, SovraStyled as _, TextRole};
use crate::workflow_panel::look::{self, Meaning};
use crate::workflow_panel::parts::{pressed_once, shown};
use crate::workflow_panel::run_step;

/// How much of a long answer is shown before a person asks for all of it.
const FEW: usize = 3;
/// Text longer than this has a way to open all of it.
const LONG_TEXT: usize = 220;

impl BoardView {
    /// Whether the run that is shown has a table on one of its cards.
    pub(super) fn has_a_table(&self) -> bool {
        self.run.as_ref().is_some_and(|run| {
            run.steps
                .values()
                .any(|step| matches!(step.gave, Some(Gave::Table { .. })))
        })
    }

    /// How wide `card` is in a place `room` rems wide: wider than the others
    /// when a table on it needs that to keep its words whole.
    pub(super) fn width_of(&self, card: &Card, room: f32, cx: &App) -> Rems {
        let t = design::tokens(cx);
        let b = &t.board;
        let wide = match self.ran(&card.step).and_then(|ran| ran.gave.as_ref()) {
            Some(Gave::Table { columns, rows, .. }) => {
                let whole = design::whole_table(columns, rows, t.space.small);
                let whole = whole + t.space.medium * 2.;
                Rems(whole.0.clamp(b.card_width.0, b.card_wide.0))
            }
            Some(
                Gave::Nothing(_)
                | Gave::Said { .. }
                | Gave::Words { .. }
                | Gave::List { .. }
                | Gave::Fields(_),
            )
            | None => b.card_width,
        };
        Rems(wide.0.min(room))
    }

    /// What stands under the words of a card in a run. `None` when its step
    /// has nothing to say.
    pub(super) fn what_came_of_it(
        &self,
        card: &Card,
        wide: Rems,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let ran = self.ran(&card.step)?;
        let around = self.around(&card.step)?;
        let t = design::tokens(cx);
        let b = &t.board;
        let mut parts: Vec<AnyElement> = Vec::new();
        // Why it did not work comes first: it is what the person has to know.
        if let Some(why) = &ran.why {
            let ink = match look::meaning(ran.state) {
                Meaning::Bad => b.failed,
                Meaning::You => b.you,
                Meaning::Quiet | Meaning::Active | Meaning::Good => t.text_secondary,
            };
            parts.push(
                Self::sentence(named("workflow-why", &card.step), why, cx)
                    .text_color(ink)
                    .into_any_element(),
            );
        }
        if let Some(would) = &ran.would {
            parts.push(
                Self::sentence(named("workflow-would", &card.step), &would.sentence, cx)
                    .into_any_element(),
            );
        }
        if let Some(gave) = &ran.gave {
            let room = wide - t.space.medium * 2.;
            parts.push(self.given(&card.step, gave, room, cx));
        }
        let looked = self.looked_into.contains(&card.step);
        let has_more = ran.exchange.is_some() || ran.would.is_some();
        if looked
            && let Some(details) =
                run_step::details(&format!("workflow-run-{}", card.step), ran, around, cx)
        {
            parts.push(details);
        }
        if has_more && ran.state != StepState::NotYet {
            let step = card.step.clone();
            parts.push(
                design::quiet_button(
                    named("workflow-details", &card.step),
                    None,
                    if looked { "Hide details" } else { "Details" },
                    None,
                    cx,
                )
                .on_click(pressed_once(cx.listener(move |this, _, _, cx| {
                    if !this.looked_into.remove(&step) {
                        this.looked_into.insert(step.clone());
                    }
                    this.list.remeasure();
                    cx.notify();
                })))
                .map(design::in_sight)
                .into_any_element(),
            );
        }
        if parts.is_empty() {
            return None;
        }
        Some(
            v_flex()
                .id(named("workflow-gave", &card.step))
                .test_support()
                .min_w_0()
                .items_start()
                .gap(t.space.compact)
                .mx(t.space.medium)
                .pt(t.space.small)
                .pb(t.space.small)
                .border_t_1()
                .border_color(b.line)
                .sovra_text(TextRole::Detail, cx)
                .text_color(t.text_secondary)
                .children(parts)
                .into_any_element(),
        )
    }

    fn sentence(id: SharedString, words: &str, _: &App) -> Div {
        let words = shown(words.to_owned());
        div().w_full().min_w_0().whitespace_normal().child(
            design::paragraph(words.clone())
                .id(id)
                .test_support()
                .role(Role::Note)
                .aria_label(words),
        )
    }

    /// Words of more than one line, such as what an AI wrote or a file holds,
    /// line by line as they were written. The edge beside them says how far
    /// they go, so none of them can pass for something Sovra says.
    fn lines(id: SharedString, words: &str, short: bool, cx: &App) -> Div {
        let mut lines = visible_lines(words);
        if lines.len() < 2 {
            return Self::sentence(id, words, cx).when(short, |text| text.line_clamp(FEW + 1));
        }
        let t = design::tokens(cx);
        let all = lines.len();
        if short {
            lines.truncate(FEW + 1);
        }
        // Long ones of a few lines share what there is to see of a short one.
        let each = (FEW + 1) / lines.len();
        let said = format!("What it gave, {all} lines: {}", lines.join("\n"));
        div().w_full().min_w_0().child(
            v_flex()
                .id(id)
                .test_support()
                .role(Role::Note)
                .aria_label(said)
                .w_full()
                .min_w_0()
                .pl(t.space.small)
                .border_l_2()
                .border_color(t.board.line)
                .whitespace_normal()
                .children(lines.into_iter().enumerate().map(|(n, line)| {
                    let row = div().w_full().min_w_0();
                    if line.is_empty() {
                        return row.h(t.space.small);
                    }
                    row.when(short, |row| row.line_clamp(each))
                        .child(design::paragraph(line).id(("line", n)))
                })),
        )
    }

    fn given(&self, step: &StepId, gave: &Gave, room: Rems, cx: &mut Context<Self>) -> AnyElement {
        let all = self.all_of.contains(step);
        let t = design::tokens(cx);
        let id = named("workflow-answer", step);
        let strong = cx.theme().foreground;
        match gave {
            Gave::Nothing(words) => Self::sentence(id, words, cx).into_any_element(),
            Gave::Said { lead, words } => {
                let (lead, words) = (shown(lead.clone()), shown(words.clone()));
                h_flex()
                    .id(id)
                    .test_support()
                    .role(Role::Note)
                    .aria_label(SharedString::from(format!("{lead} {words}")))
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap_x(t.space.compact)
                    .child(lead)
                    .child(
                        div()
                            .min_w_0()
                            .whitespace_normal()
                            .text_color(strong)
                            .font_weight(FontWeight::MEDIUM)
                            .child(words),
                    )
                    .into_any_element()
            }
            Gave::Words { text, cut } => {
                let long = text.chars().count() > LONG_TEXT || text.lines().count() > FEW + 1;
                let short = long && !all;
                v_flex()
                    .w_full()
                    .min_w_0()
                    .items_start()
                    .gap(t.space.compact)
                    .child(Self::lines(id, text, short, cx).text_color(strong))
                    .when(*cut && !short, |words| {
                        words.child("There is more. The steps after this one were given all of it.")
                    })
                    .children(long.then(|| Self::see_all(step, "Show all of it", all, cx)))
                    .into_any_element()
            }
            Gave::List { items, total } => {
                let few = if all {
                    items.len()
                } else {
                    FEW.min(items.len())
                };
                v_flex()
                    .id(id)
                    .test_support()
                    .role(Role::List)
                    .aria_label("What came back")
                    .w_full()
                    .min_w_0()
                    .items_start()
                    .gap(t.space.hair)
                    .children(items.iter().take(few).map(|item| {
                        div()
                            .w_full()
                            .min_w_0()
                            .text_color(strong)
                            .map(|line| {
                                if all {
                                    line.whitespace_normal()
                                } else {
                                    line.truncate()
                                }
                            })
                            .child(shown(item.clone()))
                    }))
                    .children(Self::rest(step, (items.len(), *total), false, all, cx))
                    .into_any_element()
            }
            Gave::Fields(fields) => {
                let few = if all {
                    fields.len()
                } else {
                    (FEW + 1).min(fields.len())
                };
                v_flex()
                    .id(id)
                    .test_support()
                    .role(Role::List)
                    .aria_label("What came back")
                    .w_full()
                    .min_w_0()
                    .items_start()
                    .gap(t.space.hair)
                    .children(fields.iter().take(few).map(|(name, value)| {
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_start()
                            .gap(t.space.small)
                            .child(
                                div()
                                    .w(relative(0.32))
                                    .flex_shrink_0()
                                    .min_w_0()
                                    .truncate()
                                    .child(shown(name.clone())),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_color(strong)
                                    .map(|value| {
                                        if all {
                                            value.whitespace_normal()
                                        } else {
                                            value.line_clamp(2)
                                        }
                                    })
                                    .child(shown(value.clone())),
                            )
                    }))
                    .children(
                        (fields.len() > FEW + 1)
                            .then(|| Self::see_all(step, "Show everything", all, cx)),
                    )
                    .into_any_element()
            }
            Gave::Table {
                columns,
                rows,
                total,
            } => Self::table(step, (columns, rows), *total, (room, all), cx),
        }
    }

    /// Rows of what an app sent. A column is there with its whole words or
    /// not at all; what has no room of its own is said under its row once all
    /// of it is asked for.
    fn table(
        step: &StepId,
        (columns, rows): (&[String], &[Vec<String>]),
        total: usize,
        (room, all): (Rems, bool),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let b = &t.board;
        let beside = design::whole_columns(columns, rows, room);
        let strong = cx.theme().foreground;
        let row = |cells: &[String], head: bool| {
            let cells: Vec<SharedString> = cells.iter().cloned().map(shown).collect();
            let mut cells = cells.into_iter();
            h_flex()
                .w_full()
                .min_w_0()
                .items_start()
                .gap(t.space.small)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .when(!head, |first| first.text_color(strong))
                        .when(!all, |first| first.line_clamp(2))
                        .children(cells.next()),
                )
                .children(cells.zip(&beside).map(|(cell, wide)| {
                    div()
                        .w(*wide)
                        .flex_shrink_0()
                        .when(!all, |cell| cell.line_clamp(2))
                        .child(cell)
                }))
        };
        let few = if all { rows.len() } else { FEW.min(rows.len()) };
        let left_out = beside.len() + 1;
        let named_columns = columns.iter().any(|name| !name.is_empty());
        v_flex()
            .id(named("workflow-answer", step))
            .test_support()
            .role(Role::Table)
            .aria_label(SharedString::from(format!("What came back: {total} rows")))
            .w_full()
            .min_w_0()
            .items_start()
            .when(named_columns, |table| {
                table.child(
                    row(columns, true)
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .pb(t.space.hair),
                )
            })
            .children(rows.iter().take(few).enumerate().map(|(at, cells)| {
                let more = cells.iter().zip(columns).skip(left_out);
                v_flex()
                    .w_full()
                    .min_w_0()
                    .py(t.space.compact)
                    .when(at > 0 || named_columns, |line| {
                        line.border_t_1().border_color(b.line)
                    })
                    .child(row(cells, false))
                    .when(all, |line| {
                        line.children(more.filter(|(cell, _)| !cell.is_empty()).map(
                            |(cell, name)| {
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .child(shown(format!("{name}: {cell}")))
                            },
                        ))
                    })
            }))
            .children(Self::rest(
                step,
                (rows.len(), total),
                columns.len() > left_out,
                all,
                cx,
            ))
            .into_any_element()
    }

    /// What follows the first few of a list: the way to see all of them, and
    /// how many there are that were not kept. `cut` is whether something of
    /// the ones that are shown has no room.
    fn rest(
        step: &StepId,
        (kept, total): (usize, usize),
        cut: bool,
        all: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if kept <= FEW && !cut {
            return None;
        }
        let words = if kept <= FEW {
            "See all of it".to_owned()
        } else if total > kept {
            format!("See the first {kept} of {total}")
        } else {
            format!("See all {kept}")
        };
        Some(
            h_flex()
                .w_full()
                .min_w_0()
                .child(Self::see_all(step, &words, all, cx))
                .into_any_element(),
        )
    }

    fn see_all(step: &StepId, words: &str, all: bool, cx: &mut Context<Self>) -> AnyElement {
        let step = step.clone();
        design::quiet_button(
            named("workflow-see-all", &step),
            None,
            if all {
                SharedString::from("Show less")
            } else {
                SharedString::from(words.to_owned())
            },
            Some(if all {
                IconName::ChevronUp
            } else {
                IconName::ChevronDown
            }),
            cx,
        )
        .on_click(pressed_once(cx.listener(move |this, _, _, cx| {
            if !this.all_of.remove(&step) {
                this.all_of.insert(step.clone());
            }
            this.list.remeasure();
            cx.notify();
        })))
        .map(design::in_sight)
        .into_any_element()
    }
}
