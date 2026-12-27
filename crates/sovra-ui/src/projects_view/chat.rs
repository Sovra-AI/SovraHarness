//! Project starters sit in the empty transcript. All typing, suggestions,
//! attachments and submission go through the shared chat composer.
use super::*;
use gpui_kit::Focusable as _;

pub(crate) fn welcome(project: &Project, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let title = if project.chats.is_empty() {
        "Start a conversation"
    } else {
        "New conversation"
    };
    let starters = [
        (
            "project-chat-note",
            "New note",
            IconName::StickyNote,
            "Add new note: ",
        ),
        (
            "project-chat-todo",
            "Add to-do",
            IconName::ListTodo,
            "Add todo to ",
        ),
        (
            "project-chat-meeting",
            "Start meeting",
            IconName::Calendar,
            "Create meeting: ",
        ),
        (
            "project-chat-help",
            "Project help",
            IconName::MessageCircle,
            "Project help",
        ),
    ];
    v_flex()
        .id("project-welcome")
        .test_support()
        .flex_1()
        .min_h_0()
        .w_full()
        .min_w_0()
        .overflow_y_scroll()
        .child(
            v_flex()
                .w_full()
                .max_w(t.chat.column_width)
                .mx_auto()
                .my_auto()
                .min_w_0()
                .gap(t.space.medium)
                .py(t.space.medium)
                .child(div().sovra_text(TextRole::PageTitle, cx).child(title))
                .child(caption(
                    "project-guidance",
                    "Ask about your files, type / for skills or choose a starting point.",
                    cx,
                ))
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .gap(t.space.small)
                        .children(starters.into_iter().map(|(id, label, icon, example)| {
                            design::button(id, label, cx)
                                .small()
                                .icon(icon)
                                .tooltip(format!("Write “{example}” in this chat"))
                                .on_click(cx.listener(move |shell, _, window, cx| {
                                    if shell.composer_input.read(cx).value().trim().is_empty() {
                                        shell.fill_composer_draft(example, window, cx);
                                    }
                                    shell
                                        .composer_input
                                        .read(cx)
                                        .focus_handle(cx)
                                        .focus(window, cx);
                                }))
                        })),
                ),
        )
        .into_any_element()
}
