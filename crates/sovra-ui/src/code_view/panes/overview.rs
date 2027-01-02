//! A pane's optional context and the first message for a new conversation.

use super::*;
use sovra_core::code::TodoStatus;

/// Keep the details short enough for a live pane. The conversation has the full changes.
const PREVIEW_FILES: usize = 3;

impl CodeView {
    pub(super) fn details_button(
        row: &SessionRow,
        expanded: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = row.id.clone();
        let verb = if expanded { "Hide" } else { "Show" };
        design::button(format!("code-agent-details-{id}"), "Details", cx)
            .small()
            .ghost()
            .flex_shrink_0()
            .toggled(expanded)
            .icon(if expanded {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })
            .accessibility_label(format!("{verb} details for {}", row.title))
            .tooltip("Folder, permissions, task and changed files")
            .on_click(cx.listener(move |view, _, _, cx| {
                view.pane_view(&id, cx).details = Some(!expanded);
                cx.notify();
            }))
            .into_any_element()
    }

    pub(super) fn agent_details(&self, row: &SessionRow, cx: &App) -> AnyElement {
        let t = design::tokens(cx);
        let field = |key: &str, name: &str, value: &str| {
            let value = visible(value).into_owned();
            let words = format!("{name} · {value}");
            h_flex()
                .id(SharedString::from(format!("code-agent-{key}-{}", row.id)))
                .test_support()
                .role(Role::Note)
                .aria_label(words)
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_start()
                .gap_x(t.space.small)
                .child(
                    div()
                        .flex_shrink_0()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(name.to_owned()),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .flex_basis(t.layout.card_min_width)
                        .whitespace_normal()
                        .sovra_text(TextRole::Caption, cx)
                        .child(value),
                )
        };
        let mut details = v_flex()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .gap(t.space.compact)
            .p(t.space.small)
            .rounded(t.radius.input)
            .sovra_surface(Surface::Canvas, cx);
        if let Some(shell) = self.shell.upgrade()
            && let Some(card) = shell.read(cx).state.code.board.get(&row.id)
        {
            if !card.asked.is_empty() {
                details = details.child(field("task", "First request", &card.asked));
            }
            if row.running
                && let Some((_, task)) = card
                    .plan_items
                    .iter()
                    .find(|(state, _)| *state == TodoStatus::InProgress)
            {
                details = details.child(field("current-step", "Current step", task));
            }
            if !card.files.is_empty() {
                let mut files = card
                    .files
                    .iter()
                    .take(PREVIEW_FILES)
                    .cloned()
                    .collect::<Vec<_>>();
                if card.files.len() > files.len() {
                    files.push(format!("{} more", card.files.len() - files.len()));
                }
                details = details.child(field("changed", "Changed files", &files.join(" · ")));
            }
        }
        if row.project != row.folder {
            details = details.child(field("project", "Project", &row.project));
        }
        details = details.child(field("folder", "Folder", &row.folder));
        if let Some(mode) = row.mode {
            details = details.child(field("permission", "Permissions", mode.label()));
        }
        let model = row.model.as_deref().unwrap_or(if row.who == BUILT_IN_NAME {
            "Project or chat default"
        } else {
            "Not reported yet"
        });
        details
            .child(field("model", "Model", model))
            .into_any_element()
    }

    /// Only for a single empty pane. Saving follows the same draft path as typing.
    pub(super) fn agent_starters(
        row: &SessionRow,
        draft: &Entity<TextareaState>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let has_draft = !draft.read(cx).value().is_empty();
        let heading = if has_draft {
            "Your draft is ready to edit."
        } else {
            "Write a message or choose an example to edit."
        };
        let mut body = v_flex()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .gap(t.space.small)
            .py(t.space.small)
            // At the edge a reply's words start at, as every quiet line of a
            // single pane.
            .child(talk_rows::quiet(
                Room::Wide,
                talk_rows::quiet_words(heading, cx)
                    .id(SharedString::from(format!(
                        "code-agent-tail-empty-{}",
                        row.id
                    )))
                    .test_support()
                    .role(Role::Status)
                    .aria_label(heading),
                cx,
            ));
        if !has_draft {
            let mut examples = h_flex().flex_1().min_w_0().flex_wrap().gap(t.space.small);
            for (key, name, text) in [
                (
                    "explain",
                    "Explain project",
                    "Explain this project in plain words. Where should I start? Leave the files unchanged.",
                ),
                (
                    "review",
                    "Review changes",
                    "Review the changes in this folder. Tell me what might go wrong and how to check it. Leave the files unchanged.",
                ),
            ] {
                let input = draft.clone();
                examples = examples.child(
                    design::button(format!("code-agent-{key}-{}", row.id), name, cx)
                        .small()
                        .accessibility_label(format!("Add example to {} · {name}", row.title))
                        .tooltip(text)
                        .on_click(cx.listener(move |_, _, window, cx| {
                            if input.read(cx).value().is_empty() {
                                input.update(cx, |input, cx| input.insert(text, window, cx));
                            }
                            input.read(cx).focus_handle(cx).focus(window, cx);
                        })),
                );
            }
            body = body.child(talk_rows::quiet(Room::Wide, examples, cx));
        }
        body.into_any_element()
    }
}
