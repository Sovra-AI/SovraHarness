//! The Review strip: every file that differs from the last commit (or a branch
//! or commit the person names), each with its changes and a way to mark it
//! reviewed, as `OpenCode`'s review view.

use super::*;

impl CodeView {
    /// Opens the Review strip and compares the folder with its last commit.
    pub(super) fn open_review(
        &mut self,
        session_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.review_base
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.dispatch(
            CodeCommand::Review {
                session_id: session_id.to_owned(),
                base: None,
            },
            cx,
        );
        self.panels.strip = Strip::Review;
    }

    fn compare_review(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let base = self.review_base.read(cx).value().trim().to_owned();
        self.dispatch(
            CodeCommand::Review {
                session_id: session_id.to_owned(),
                base: (!base.is_empty()).then_some(base),
            },
            cx,
        );
    }

    pub(super) fn review_strip(
        &mut self,
        session: &CodeSessionSummary,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let review = self
            .shell
            .upgrade()
            .and_then(|shell| shell.read(cx).state.code.reviews.get(&session.id).cloned());
        let id = session.id.clone();
        let mut panel = v_flex()
            .id("code-review-panel")
            .test_support()
            .role(Role::Group)
            .aria_label("Review changes")
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .p(t.space.medium)
            .sovra_surface(Surface::Subtle, cx)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .gap(t.space.small)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .sovra_text(TextRole::SectionTitle, cx)
                            .child("Review changes"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .flex_basis(t.layout.card_min_width)
                            .min_w_0()
                            .child(
                                Input::new(&self.review_base)
                                    .id("code-review-base")
                                    .aria_label("Compare with a branch or commit; empty for the last commit")
                                    .w_full(),
                            ),
                    )
                    .child({
                        let id = id.clone();
                        design::button("code-review-compare", "Compare", cx)
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.compare_review(&id, cx);
                            }))
                    })
                    .child(
                        design::button("code-review-close", "", cx)
                            .ghost()
                            .icon(IconName::Close)
                            .accessibility_label("Close Review")
                            .tooltip("Back to the conversation (Esc)")
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.panels.strip = Strip::None;
                                cx.notify();
                            })),
                    ),
            );
        let Some((base, files, more)) = review else {
            return panel
                .child(
                    div()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child("Looking for changes…"),
                )
                .into_any_element();
        };
        let against = base.unwrap_or_else(|| "the last commit".to_owned());
        let reviewed = files
            .iter()
            .filter(|file| self.reviewed.contains(&(id.clone(), file.path.clone())))
            .count();
        panel = panel.child(
            div()
                .id("code-review-summary")
                .test_support()
                .role(Role::Status)
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child(if files.is_empty() {
                    format!("Nothing differs from {against}.")
                } else {
                    format!(
                        "{} {} differ from {against} · {reviewed} reviewed{}",
                        files.len(),
                        if files.len() == 1 { "file" } else { "files" },
                        if more > 0 {
                            format!(" · {more} more not shown")
                        } else {
                            String::new()
                        }
                    )
                }),
        );
        for (index, file) in files.iter().enumerate() {
            let key = (id.clone(), file.path.clone());
            let done = self.reviewed.contains(&key);
            let mut row = v_flex()
                .id(("code-review-file", index))
                .test_support()
                .w_full()
                .min_w_0()
                .gap(t.space.compact)
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .gap(t.space.small)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .sovra_text(TextRole::Body, cx)
                                .child(file.path.clone()),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .sovra_text(TextRole::Caption, cx)
                                .text_color(t.text_secondary)
                                .child(if file.created {
                                    format!("new · +{}", file.added)
                                } else {
                                    format!("+{} −{}", file.added, file.removed)
                                }),
                        )
                        .child(
                            design::button(
                                ("code-review-mark", index),
                                if done { "Reviewed" } else { "Mark reviewed" },
                                cx,
                            )
                            .ghost()
                            .small()
                            .icon(IconName::Check)
                            .selected(done)
                            .accessibility_label(format!(
                                "{} {}",
                                if done { "Reviewed:" } else { "Mark reviewed:" },
                                file.path
                            ))
                            .on_click(cx.listener(
                                move |view, _, _, cx| {
                                    if !view.reviewed.remove(&key) {
                                        view.reviewed.insert(key.clone());
                                    }
                                    cx.notify();
                                },
                            )),
                        ),
                );
            // A reviewed file folds away, so what is left to read stays in view.
            if !done {
                row = row.child(transcript::diff_view(
                    file,
                    &format!("review-{}", file.path),
                    cx,
                ));
            }
            panel = panel.child(row);
        }
        panel.into_any_element()
    }
}
