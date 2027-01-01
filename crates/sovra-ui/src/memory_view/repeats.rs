//! Check for repeats: the same thing saved twice. What has the same words is
//! joined at once, and what is only close waits for the person. Nothing is
//! removed. The page says what will happen before it does, and what it did.

use super::*;
use list::details;
use sovra_core::{
    MemoryDuplicateReport, MemorySameDetail, MemoryStatementPair, check_memory_duplicates,
    confirm_memory_duplicate, stored_version_link,
};

fn pairs(count: usize) -> String {
    if count == 1 {
        "1 pair".into()
    } else {
        format!("{count} pairs")
    }
}

impl MemoryView {
    /// Whether the store has this pair as one wording after the other, or was
    /// just asked to.
    fn joined(&self, pair: &MemoryStatementPair) -> bool {
        stored_version_link(&self.list.page.facts, &pair.newer, &pair.older)
            || self
                .links_sent
                .contains(&(pair.newer.clone(), pair.older.clone()))
    }

    fn check_repeats(&mut self, cx: &mut Context<Self>) {
        if self.changes.loading {
            return;
        }
        let report = check_memory_duplicates(&self.list.page.facts);
        let links: Vec<MemorySameDetail> = report
            .exact
            .iter()
            .filter(|pair| !self.joined(pair))
            .map(|pair| MemorySameDetail {
                newer: pair.newer.clone(),
                older: pair.older.clone(),
            })
            .collect();
        let (same, close) = (report.exact.len(), report.near.len());
        self.duplicates = Some(report);
        if links.is_empty() {
            self.say(
                Spot::Repeats,
                match (same, close) {
                    (0, 0) => "Nothing is saved twice here. Nothing was changed.".to_owned(),
                    (0, _) => "No two have the same words. Nothing was changed.".to_owned(),
                    (count, _) => format!(
                        "{} with the same words, joined before. Nothing was changed.",
                        pairs(count)
                    ),
                },
            );
            cx.notify();
            return;
        }
        for link in &links {
            self.links_sent
                .insert((link.newer.clone(), link.older.clone()));
        }
        self.change(MemoryAction::KeepSameDetails(links), cx);
    }

    /// The person says that two details are the same one.
    fn join(&mut self, newer: &FactId, older: &FactId, cx: &mut Context<Self>) {
        if self.changes.loading {
            return;
        }
        let pair = self.duplicates.as_ref().and_then(|report| {
            report
                .near
                .iter()
                .find(|pair| pair.newer == *newer && pair.older == *older)
                .cloned()
        });
        let confirmed = self
            .duplicates
            .as_mut()
            .is_some_and(|report| confirm_memory_duplicate(report, newer, older));
        if confirmed
            && !stored_version_link(&self.list.page.facts, newer, older)
            && self.links_sent.insert((newer.clone(), older.clone()))
        {
            // Shown as joined now; put back if the store refuses.
            self.joins_waiting.extend(pair);
            self.change(
                MemoryAction::KeepSameDetails(vec![MemorySameDetail {
                    newer: newer.clone(),
                    older: older.clone(),
                }]),
                cx,
            );
        } else {
            cx.notify();
        }
    }

    /// The person says that two details are not the same one.
    fn keep_both(&mut self, newer: &FactId, older: &FactId, cx: &mut Context<Self>) {
        if let Some(report) = &mut self.duplicates {
            report
                .near
                .retain(|pair| pair.newer != *newer || pair.older != *older);
        }
        self.say(Spot::Repeats, "Kept as two details. Nothing was changed.");
        cx.notify();
    }

    pub(super) fn duplicate_check(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let count = self.list.page.facts.len();
        let page = v_flex()
            .id("memory-repeats")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .child(parts::caption(
                "memory-duplicate-what",
                "Sovra compares the details of one page of your list. Two with the same words are joined at once: both stay in the list, and the older one counts as the earlier wording. Where the words are only close, you are asked first. Nothing is removed.",
                cx,
            ))
            .child(self.list_state(cx));
        if count == 0 {
            return page;
        }
        let words = if self.joining() {
            "Joining…".to_owned()
        } else if count == 1 {
            "Check this detail".to_owned()
        } else {
            format!("Check these {}", details(count))
        };
        let report = self.duplicates.as_ref();
        page.child(
            h_flex().child(design::in_sight(
                design::resting(
                    design::action_button("memory-duplicate-check", words, cx),
                    self.changes.loading || self.list.loading,
                    cx,
                )
                .on_click(cx.listener(|view, _, _, cx| view.check_repeats(cx))),
            )),
        )
        .children(self.said_at(Spot::Repeats, cx))
        .children(report.and_then(|report| self.exact_block(report, cx)))
        .children(report.and_then(|report| self.near_block(report, cx)))
        .child(self.turn_pages(cx))
    }

    fn joining(&self) -> bool {
        self.changes.loading && self.sent == Some(Sent::Joins)
    }

    fn exact_block(
        &self,
        report: &MemoryDuplicateReport,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if report.exact.is_empty() {
            return None;
        }
        let t = design::tokens(cx);
        let state = if self.joining() {
            "These are being joined:"
        } else if report.exact.iter().all(|pair| self.joined(pair)) {
            "These are joined. Both stay in your list, and the older one counts as the earlier wording:"
        } else {
            "These have the same words and are not joined yet:"
        };
        Some(
            v_flex()
                .id("memory-duplicate-exact")
                .test_support()
                .role(Role::Group)
                .aria_label(state)
                .w_full()
                .min_w_0()
                .gap(t.space.small)
                .child(parts::caption("memory-duplicate-joined", state, cx))
                .children(report.exact.iter().enumerate().map(|(index, pair)| {
                    let words: SharedString = if pair.older_words == pair.newer_words {
                        format!("“{}”, saved twice", pair.newer_words).into()
                    } else {
                        format!("“{}” and “{}”", pair.older_words, pair.newer_words).into()
                    };
                    div()
                        .id(("memory-duplicate-pair", index))
                        .test_support()
                        .role(Role::Paragraph)
                        .aria_label(words.clone())
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Body, cx)
                        .child(design::paragraph(words))
                }))
                .into_any_element(),
        )
    }

    fn near_block(
        &self,
        report: &MemoryDuplicateReport,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if report.near.is_empty() {
            return None;
        }
        let t = design::tokens(cx);
        Some(
            v_flex()
                .w_full()
                .min_w_0()
                .gap(t.space.medium)
                .child(parts::caption(
                    "memory-duplicate-near-note",
                    "These are close, but not in the same words. Are they the same?",
                    cx,
                ))
                .children(
                    report
                        .near
                        .iter()
                        .enumerate()
                        .map(|(index, pair)| self.near_pair(index, pair, cx)),
                )
                .into_any_element(),
        )
    }

    fn near_pair(
        &self,
        index: usize,
        pair: &MemoryStatementPair,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let said = |id: &'static str, before: &'static str, words: &str| {
            let words: SharedString = format!("{before}: {words}").into();
            div()
                .id((id, index))
                .test_support()
                .role(Role::Paragraph)
                .aria_label(words.clone())
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .child(design::paragraph(words))
        };
        let older = said("memory-duplicate-older", "Older", &pair.older_words);
        let newer = said("memory-duplicate-newer", "Newer", &pair.newer_words);
        let (same_newer, same_older) = (pair.newer.clone(), pair.older.clone());
        let (two_newer, two_older) = (pair.newer.clone(), pair.older.clone());
        v_flex()
            .id(("memory-duplicate-near", index))
            .test_support()
            .role(Role::Group)
            .aria_label("Are these the same?")
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .p(t.space.medium)
            .sovra_surface(Surface::Subtle, cx)
            .child(older)
            .child(newer)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(design::in_sight(
                        design::resting(
                            design::calm_button(
                                ("memory-duplicate-confirm", index),
                                "Yes, join them",
                                cx,
                            ),
                            self.changes.loading,
                            cx,
                        )
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.join(&same_newer, &same_older, cx);
                        })),
                    ))
                    .child(design::in_sight(
                        design::calm_button(("memory-duplicate-keep", index), "No, keep both", cx)
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.keep_both(&two_newer, &two_older, cx);
                            })),
                    )),
            )
            .into_any_element()
    }
}
