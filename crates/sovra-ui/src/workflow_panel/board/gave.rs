//! What a step gave in a run, under its card: an answer in a few words, a
//! small table, or a sentence that says why it did not work.
//!
//! All of it is laid out by `sovra_core::workflows::gave`. What another app
//! wrote is shown as plain text: nothing in it can be pressed.

use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, Div, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, div, relative,
};
use sovra_core::workflows::{Card, Gave, StepId, StepState};

use super::{BoardView, named};
use crate::design::{self, SovraStyled as _, TextRole};
use crate::workflow_panel::look::{self, Meaning};
use crate::workflow_panel::parts::shown;
use crate::workflow_panel::run_step;

/// How much of a long answer is shown before a person asks for all of it.
const FEW: usize = 3;
/// Text longer than this has a way to open all of it.
const LONG_TEXT: usize = 220;

/// How wide each column of a table is, as a part of the whole. A column gets
/// room by what is in it, and none so little that it says nothing.
fn widths(columns: &[String], rows: &[Vec<String>]) -> Vec<f32> {
    const LEAST: usize = 5;
    const MOST: usize = 26;
    let wants: Vec<usize> = columns
        .iter()
        .enumerate()
        .map(|(at, name)| {
            rows.iter()
                .filter_map(|row| row.get(at))
                .chain([name])
                .map(|cell| cell.chars().count())
                .max()
                .unwrap_or(LEAST)
                .clamp(LEAST, MOST)
        })
        .collect();
    let part = |want: usize| u16::try_from(want).map_or(1., f32::from);
    let all: f32 = wants.iter().copied().map(part).sum();
    wants.into_iter().map(|want| part(want) / all).collect()
}

impl BoardView {
    /// What stands under the words of a card in a run. `None` when its step
    /// has nothing to say.
    pub(super) fn what_came_of_it(
        &self,
        card: &Card,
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
            parts.push(self.given(&card.step, gave, cx));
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
                design::text_button(
                    named("workflow-details", &card.step),
                    if looked { "Hide details" } else { "Details" },
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.looked_into.remove(&step) {
                        this.looked_into.insert(step.clone());
                    }
                    this.list.remeasure();
                    cx.notify();
                }))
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

    fn given(&self, step: &StepId, gave: &Gave, cx: &mut Context<Self>) -> AnyElement {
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
                    .gap_x(t.space.hair)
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
                    .child(
                        Self::sentence(id, text, cx)
                            .text_color(strong)
                            .when(short, |text| text.line_clamp(FEW + 1)),
                    )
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
                    .children(Self::rest(step, items.len(), *total, all, cx))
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
            } => Self::table(step, columns, rows, *total, all, cx),
        }
    }

    fn table(
        step: &StepId,
        columns: &[String],
        rows: &[Vec<String>],
        total: usize,
        all: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let b = &t.board;
        let widths = widths(columns, rows);
        let strong = cx.theme().foreground;
        let row = |cells: &[String], first: bool| {
            h_flex().w_full().min_w_0().items_start().children(
                cells
                    .iter()
                    .zip(&widths)
                    .enumerate()
                    .map(|(at, (cell, wide))| {
                        div()
                            .w(relative(*wide))
                            .flex_shrink_0()
                            .min_w_0()
                            .pr(t.space.small)
                            .when(at == 0 && !first, |cell| cell.text_color(strong))
                            .map(|cell| {
                                if all && !first {
                                    cell.whitespace_normal()
                                } else {
                                    cell.truncate()
                                }
                            })
                            .child(shown(cell.clone()))
                    }),
            )
        };
        let few = if all { rows.len() } else { FEW.min(rows.len()) };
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
                row(cells, false)
                    .py(t.space.hair)
                    .when(at > 0 || named_columns, |line| {
                        line.border_t_1().border_color(b.line)
                    })
            }))
            .children(Self::rest(step, rows.len(), total, all, cx))
            .into_any_element()
    }

    /// What follows the first few of a list: the way to see all of them, and
    /// how many there are that were not kept.
    fn rest(
        step: &StepId,
        kept: usize,
        total: usize,
        all: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if kept <= FEW {
            return None;
        }
        let t = design::tokens(cx);
        let words = if total > kept {
            format!("See the first {kept} of {total}")
        } else {
            format!("See all {kept}")
        };
        Some(
            div()
                .pt(t.space.hair)
                .child(Self::see_all(step, &words, all, cx))
                .into_any_element(),
        )
    }

    fn see_all(step: &StepId, words: &str, all: bool, cx: &mut Context<Self>) -> AnyElement {
        let step = step.clone();
        design::text_button(
            named("workflow-see-all", &step),
            if all {
                SharedString::from("Show less")
            } else {
                SharedString::from(words.to_owned())
            },
            cx,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            if !this.all_of.remove(&step) {
                this.all_of.insert(step.clone());
            }
            this.list.remeasure();
            cx.notify();
        }))
        .map(design::in_sight)
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::widths;

    #[test]
    fn a_column_gets_room_by_what_is_in_it() {
        let names = ["Task", "Due", "Done"].map(str::to_owned);
        let rows = [
            ["Send the invoice to Acme", "Tue 29 Dec", "No"].map(str::to_owned),
            ["Book the plumber", "Thu 31 Dec", "No"].map(str::to_owned),
        ]
        .map(Vec::from);
        let wide = widths(&names, &rows);
        assert!((wide.iter().sum::<f32>() - 1.).abs() < 0.001);
        let [task, due, done] = wide.as_slice() else {
            panic!("three columns");
        };
        assert!(task > due && due > done);
        // One long column leaves room for the others.
        let long = [vec!["x".repeat(400), "Yes".to_owned(), String::new()]];
        assert!(widths(&names, &long).iter().all(|part| *part > 0.12));
    }
}
