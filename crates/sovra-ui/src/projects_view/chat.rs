//! Compose on the project itself. Opening a project never creates a chat.
//! Only the regular chat sends messages, so replies, retries and permissions
//! are the same as when the person starts from a project mention.
use super::{Panel, ProjectsView};
use crate::design;
use crate::shell::Shell;
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    Disableable as _, Sizable as _,
    button::ButtonVariants as _,
    h_flex,
    input::{InputEvent, Textarea, TextareaState},
    v_flex,
};
use gpui_kit::{
    AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Role, StatefulInteractiveElement as _, Styled as _, Subscription,
    TestSupportExt as _, WeakEntity, Window, div, prelude::FluentBuilder as _,
};
use sovra_core::NavTab;
use sovra_core::projects::Project;

pub(super) struct Composer {
    shell: WeakEntity<Shell>,
    project: String,
    input: Entity<TextareaState>,
    starters: bool,
    _events: Subscription,
}

impl ProjectsView {
    pub(super) fn prepare_composer(
        &mut self,
        project: Option<&Project>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A text field's undo history belongs to one project. Keep fields
        // with unsent words and release empty ones when leaving a project.
        self.messages.retain(|id, field| {
            project.is_some_and(|p| p.id == *id)
                || !field.read(cx).input.read(cx).value().is_empty()
        });
        let Some(project) = project else { return };
        let starters = self.panel == Panel::Closed;
        let field = self.messages.entry(project.id.clone()).or_insert_with(|| {
            cx.new(|cx| Composer::new(self.shell.clone(), project.id.clone(), starters, window, cx))
        });
        if field.read(cx).starters != starters {
            field.update(cx, |field, cx| {
                field.starters = starters;
                cx.notify();
            });
        }
    }
}

impl Composer {
    fn new(
        shell: WeakEntity<Shell>,
        project: String,
        starters: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 6)
                .submit_on_enter(true)
                .placeholder("Ask about this project or add a note")
        });
        let events = cx.subscribe_in(&input, window, |view, _, event, window, cx| match event {
            InputEvent::PressEnter {
                secondary: false,
                shift: false,
            } => view.send(window, cx),
            InputEvent::Change | InputEvent::Focus | InputEvent::Blur => cx.notify(),
            InputEvent::PressEnter { .. } => {}
        });
        Self {
            shell,
            project,
            input,
            starters,
            _events: events,
        }
    }

    fn send(&self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value();
        if text.trim().is_empty() {
            return;
        }
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        shell.update(cx, |shell, cx| {
            let state = &shell.state;
            if state.active_tab != NavTab::Projects
                || state.projects.opened().is_none_or(|p| p.id != self.project || !p.is_active())
            {
                return;
            }
            if text.trim_start().starts_with('@')
                && !matches!(shell.project_reference(&text), Some(Ok((id, rest))) if id == self.project && !rest.is_empty())
            {
                shell.state.projects.notice = Some(
                    "This box sends to the project above. Leave out the @name, or open Chat to choose another project.".into(),
                );
                shell.refresh(cx);
                return;
            }
            // A project can also include a conversation with other helpers.
            // The page itself never addresses those helpers implicitly.
            if state.room.is_ordinary() && state.chat_project().is_some_and(|p| p.id == self.project) {
                shell.select_tab(NavTab::Chat, cx);
            } else {
                shell.start_project_chat(&self.project, window, cx);
                if shell.state.chat_project().is_none_or(|p| p.id != self.project) {
                    shell.state.projects.notice = Some(
                        "This chat couldn't open. Your message is still here. Try again.".into(),
                    );
                    shell.refresh(cx);
                    return;
                }
            }
            let draft = shell.pending_composer_text.take().unwrap_or_else(|| {
                shell.composer_input.read(cx).value().to_string()
            });
            let files = shell.state.file_drafts.get(&shell.state.session_id)
                .is_some_and(|draft| !draft.files.is_empty());
            let review = files || !draft.trim().is_empty();
            let message = if draft.trim().is_empty() {
                text.to_string()
            } else {
                format!("{draft}\n{text}")
            };
            shell.fill_composer_draft(&message, window, cx);
            shell.composer_input.read(cx).focus_handle(cx).focus(window, cx);
            self.input.update(cx, |input, cx| input.set_value("", window, cx));
            if review {
                shell.project_draft_notice(
                    "This chat already had a draft. Review the message and any attachments before sending.",window,cx
                );
            } else {
                shell.skill_menu.dismissed = true;
                shell.submit_composer(window, cx);
            }
        });
        cx.notify();
    }
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = design::tokens(cx);
        let c = &t.chat;
        let ready = !self.input.read(cx).value().trim().is_empty();
        let focused = self.input.read(cx).focus_handle(cx).is_focused(window);
        let send = design::round_icon_button("project-chat-send", c.send_size)
            .icon(IconName::ArrowUp)
            .tooltip("Send to project chat")
            .accessibility_label("Send to project chat")
            .disabled(!ready)
            .on_click(cx.listener(|view, _, window, cx| view.send(window, cx)));
        let send = if ready {
            send.bg(c.send_ready_background)
                .text_color(c.send_ready_foreground)
        } else {
            send.ghost().text_color(c.send_idle_foreground)
        };
        let bar = h_flex()
            .id("project-chat-composer")
            .test_support()
            .role(Role::Group)
            .aria_label("Project chat")
            .w_full()
            .min_w_0()
            .items_end()
            .pl(t.space.medium)
            .pr(t.space.small)
            .py(t.space.small)
            .gap(t.space.small)
            .bg(c.composer_background)
            .rounded(c.composer_radius)
            .border_1()
            .border_color(if focused {
                c.composer_focus_border
            } else {
                c.composer_border
            })
            .when(focused, |bar| {
                bar.shadow(vec![c.composer_focus_glow.clone()])
            })
            .when(design::is_rtl(cx), gpui_kit::Styled::flex_row_reverse)
            .child(
                div()
                    .id("project-chat-input")
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .py(t.space.compact)
                    .child(
                        Textarea::new(&self.input)
                            .aria_label("Message this project")
                            .on_paste(|_, _, cx| crate::remote_control_view::is_remote_input(cx))
                            .appearance(false)
                            .bordered(false),
                    ),
            )
            .child(send);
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
            .w_full()
            .max_w(c.column_width)
            .min_w_0()
            .gap(t.space.small)
            .child(bar)
            .when(self.starters && !ready, |column| {
                column.child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .gap(t.space.compact)
                        .children(starters.into_iter().map(|(id, label, icon, example)| {
                            design::button(id, label, cx)
                                .ghost()
                                .small()
                                .icon(icon)
                                .tooltip(format!("Write “{example}” in project chat"))
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.input.update(cx, |input, cx| {
                                        if input.value().trim().is_empty() {
                                            input.set_value(example, window, cx);
                                            input.set_selected_range(
                                                example.len()..example.len(),
                                                cx,
                                            );
                                        }
                                        input.focus(window, cx);
                                    });
                                    cx.notify();
                                }))
                        })),
                )
            })
    }
}
