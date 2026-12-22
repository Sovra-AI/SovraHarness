//! Coding workspaces stay in Code. This page stores links, not permission to
//! read a repository, run code, or start a request with a helper.
use super::{Panel, ProjectsView, caption, section_title};
use crate::{
    RuntimeClient,
    design::{self, SovraStyled as _, Surface, TextRole},
};
use gpui_kit::component::{
    Disableable as _, Sizable as _, button::ButtonVariants as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _,
    TestSupportExt as _, Window, div,
};
use sovra_core::{
    Command, NavTab,
    code::{CodeCommand, board::folder_name},
    projects::{Project, ProjectCommand},
};

impl ProjectsView {
    pub(super) fn list_code(&mut self, cx: &mut Context<Self>) {
        self.panel = Panel::Coding;
        let error = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Code(CodeCommand::ListProjects))
            .err();
        let _ = self.shell.update(cx, |shell, _| {
            shell.state.projects.coding_choices = error.map(|e| Err(e.to_string()));
        });
        cx.notify();
    }

    fn change_link(&mut self, id: &str, folder: &str, linked: bool, cx: &mut Context<Self>) {
        if !linked && !self.row_press() {
            return;
        }
        let command = ProjectCommand::SetCodeLink {
            id: id.into(),
            folder: folder.into(),
            linked,
        };
        if cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Projects(command))
            .is_err()
        {
            self.say("The link could not be saved. Try again.".into(), cx);
        }
    }

    pub(super) fn open_code(
        &mut self,
        folder: String,
        add_to: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let _ = self.shell.update(cx, |shell, cx| {
            match shell
                .code_view
                .update(cx, |code, cx| code.open_linked(folder, add_to, cx))
            {
                Ok(()) => {
                    self.panel = Panel::Closed;
                    shell.select_tab(NavTab::Code, cx);
                }
                Err(message) => {
                    shell.state.projects.notice = Some(message.to_owned());
                    shell.refresh(cx);
                }
            }
        });
    }

    fn choose_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.open_id(cx) else { return };
        if crate::remote_control_view::is_remote_input(cx) {
            self.say(
                "Choose a folder on the computer, or link an existing coding project below.".into(),
                cx,
            );
            return;
        }
        let selection = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open in Code and link".into()),
        });
        self.picker = Some(cx.spawn_in(window, async move |this, cx| {
            let result = selection.await;
            let _ = this.update(cx, |view, cx| {
                // A late picker result must never change a different project.
                let visible = view.shell.upgrade().is_some_and(|shell| {
                    shell.read(cx).state.active_tab == NavTab::Projects
                });
                if !visible || view.panel != Panel::Coding || view.open_id(cx).as_ref() != Some(&id) {
                    return;
                }
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(folder) = paths.first().and_then(|p| p.to_str()) {
                            view.open_code(folder.to_owned(), Some(id), cx);
                        } else {
                            view.say("Choose one folder with a readable name.".into(), cx);
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => {
                        let message = "The folder picker could not open. Try again or choose a coding project below.";
                        view.say(message.into(), cx);
                    }
                }
            });
        }));
    }

    pub(super) fn code_panel(&self, project: &Project, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let help = "Choose a project below, or open a folder in Code to link it. An empty folder works too. Chats here know the name. To let chats read the files, use Add → Folder separately.";
        let mut panel = v_flex()
            .id("project-code-picker")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .p(t.space.medium)
            .sovra_surface(Surface::Matte, cx)
            .child(section_title(
                "project-code-heading",
                "Link a coding project",
                cx,
            ))
            .child(caption("project-code-help", help, cx))
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        design::button("project-code-choose", "Choose folder…", cx)
                            .accessibility_label("Choose a folder to open in Code and link here")
                            .on_click(
                                cx.listener(|view, _, window, cx| view.choose_code(window, cx)),
                            ),
                    )
                    .child(
                        design::button("project-code-done", "Done", cx)
                            .on_click(cx.listener(|view, _, _, cx| view.toggle(Panel::Coding, cx))),
                    ),
            );
        let Some(shell) = self.shell.upgrade() else {
            return panel.into_any_element();
        };
        let choices = shell.read(cx).state.projects.coding_choices.as_ref();
        panel = match choices {
            None => panel.child(caption(
                "project-code-loading",
                "Finding coding projects…",
                cx,
            )),
            Some(Err(error)) => panel
                .child(caption("project-code-error", error.clone(), cx))
                .child(
                    design::button("project-code-retry", "Try again", cx)
                        .on_click(cx.listener(|view, _, _, cx| view.list_code(cx))),
                ),
            Some(Ok(keys)) if keys.is_empty() => panel.child(caption(
                "project-code-empty",
                "There are no open coding projects yet.",
                cx,
            )),
            Some(Ok(keys)) => panel.children(keys.iter().enumerate().map(|(i, key)| {
                let id = project.id.clone();
                let key = key.clone();
                let linked = project.code_projects.contains(&key);
                let action = if linked { "Linked" } else { "Link" };
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.small)
                    .items_center()
                    .child(folder_label(&key, cx))
                    .child(
                        design::button(("project-code-link", i), action, cx)
                            .small()
                            .disabled(linked)
                            .accessibility_label(format!("{action} coding project {key}"))
                            .tooltip(key.clone())
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.change_link(&id, &key, true, cx);
                            })),
                    )
            })),
        };
        panel.into_any_element()
    }

    pub(super) fn linked_code(project: &Project, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(section_title("project-code-title", "Coding projects", cx))
            .children(project.code_projects.iter().enumerate().map(|(i, key)| {
                let id = project.id.clone();
                let link = key.clone();
                let remove = key.clone();
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.compact)
                    .items_center()
                    .child(
                        design::button(("project-code-open", i), "", cx)
                            .ghost()
                            .flex_1()
                            .min_w_0()
                            .justify_start()
                            .accessibility_label(format!("Open {key} in Code"))
                            .tooltip(key.clone())
                            .child(folder_label(key, cx))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.open_code(link.clone(), None, cx);
                            })),
                    )
                    .child(
                        design::button(("project-code-unlink", i), "Unlink", cx)
                            .small()
                            .ghost()
                            .accessibility_label(format!("Unlink coding project {key}"))
                            .tooltip("Keep the project in Code and remove only this link.")
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.change_link(&id, &remove, false, cx);
                            })),
                    )
            }))
            .into_any_element()
    }
}

fn folder_label(key: &str, cx: &Context<ProjectsView>) -> impl IntoElement + use<> {
    v_flex()
        .flex_1()
        .min_w_0()
        .child(
            div()
                .w_full()
                .truncate()
                .text_left()
                .sovra_text(TextRole::Body, cx)
                .child(folder_name(key).to_owned()),
        )
        .child(
            div()
                .w_full()
                .truncate()
                .text_left()
                .sovra_text(TextRole::Caption, cx)
                .text_color(design::tokens(cx).text_secondary)
                .child(key.to_owned()),
        )
}
