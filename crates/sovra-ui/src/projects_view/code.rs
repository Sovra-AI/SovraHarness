//! Coding workspaces stay in Code. This page stores links, not permission to
//! read a repository, run code, or start a request with a helper.
use super::parts::{self, Kind, Line};
use super::{Panel, ProjectsView, caption};
use crate::{RuntimeClient, design};
use gpui_kit::assets::IconName;
use gpui_kit::component::{Disableable as _, button::Button, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Context, ElementId, InteractiveElement as _, IntoElement, ParentElement as _,
    Styled as _, TestSupportExt as _, Window,
};
use sovra_core::{
    Command, NavTab,
    code::{CodeCommand, board::folder_name},
    projects::{Project, ProjectCommand},
};

impl ProjectsView {
    pub(super) fn list_code(&mut self, cx: &mut Context<Self>) {
        self.go(Panel::Coding, cx);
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
                    self.menu = None;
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
        let help = "Choose a project below, or open a folder in Code to link it. An empty folder works too. Chats here know the name. To let chats read the files, use Add → A folder separately.";
        let panel = v_flex()
            .id("project-code-picker")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .child(parts::panel_head(
                Self::back(cx),
                "project-code-heading",
                "Link a coding project",
                Vec::new(),
                cx,
            ))
            .child(caption("project-code-help", help, cx))
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(design::in_sight(
                        design::calm_button("project-code-choose", "Choose folder…", cx)
                            .accessibility_label("Choose a folder to open in Code and link here")
                            .on_click(
                                cx.listener(|view, _, window, cx| view.choose_code(window, cx)),
                            ),
                    ))
                    .child(design::in_sight(
                        design::calm_button("project-code-done", "Done", cx)
                            .on_click(cx.listener(|view, _, _, cx| view.go(Panel::Closed, cx))),
                    )),
            );
        let Some(shell) = self.shell.upgrade() else {
            return panel.into_any_element();
        };
        let choices = shell.read(cx).state.projects.coding_choices.clone();
        match choices {
            None => panel.child(caption(
                "project-code-loading",
                "Finding coding projects…",
                cx,
            )),
            Some(Err(error)) => panel.child(parts::problem(
                "project-code-error",
                error,
                Some(
                    design::in_sight(
                        design::text_button("project-code-retry", "Try again", cx)
                            .mx_0()
                            .on_click(cx.listener(|view, _, _, cx| view.list_code(cx))),
                    )
                    .into_any_element(),
                ),
                cx,
            )),
            Some(Ok(keys)) if keys.is_empty() => panel.child(caption(
                "project-code-empty",
                "There are no open coding projects yet.",
                cx,
            )),
            Some(Ok(keys)) => panel.child(v_flex().w_full().min_w_0().gap(t.space.hair).children(
                keys.into_iter().enumerate().map(|(i, key)| {
                    let id = project.id.clone();
                    let linked = project.code_projects.contains(&key);
                    let action = if linked { "Linked" } else { "Link" };
                    parts::row(cx).child(design::in_sight(
                        folder_line(
                            ("project-code-link", i),
                            format!("{action} coding project {key}"),
                            &key,
                            linked,
                            cx,
                        )
                        .disabled(linked)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.change_link(&id, &key, true, cx);
                        })),
                    ))
                }),
            )),
        }
        .into_any_element()
    }

    pub(super) fn linked_code(project: &Project, cx: &mut Context<Self>) -> AnyElement {
        let rows: Vec<_> = project
            .code_projects
            .iter()
            .enumerate()
            .map(|(i, key)| {
                let id = project.id.clone();
                let link = key.clone();
                let remove = key.clone();
                parts::row(cx)
                    .child(design::in_sight(
                        folder_line(
                            ("project-code-open", i),
                            format!("Open {key} in Code"),
                            key,
                            false,
                            cx,
                        )
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.open_code(link.clone(), None, cx);
                        })),
                    ))
                    .child(design::in_sight(
                        design::text_button(("project-code-unlink", i), "Unlink", cx)
                            .mx_0()
                            .flex_shrink_0()
                            .accessibility_label(format!("Unlink coding project {key}"))
                            .tooltip("Keep the project in Code and remove only this link.")
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.change_link(&id, &remove, false, cx);
                            })),
                    ))
            })
            .collect();
        parts::part(
            "project-part-code",
            "project-code-title",
            "Coding projects",
            None,
            cx,
        )
        .children(rows)
        .into_any_element()
    }
}

fn folder_line(
    id: impl Into<ElementId>,
    spoken: String,
    key: &str,
    linked: bool,
    cx: &App,
) -> Button {
    parts::line(
        id,
        spoken,
        Line {
            icon: if linked {
                IconName::Check
            } else {
                IconName::Code
            },
            kind: if linked { Kind::Off } else { Kind::Code },
            name: folder_name(key).to_owned().into(),
            detail: if linked {
                "Linked to this project".into()
            } else {
                key.to_owned().into()
            },
            told: None,
        },
        false,
        cx,
    )
    .tooltip(key.to_owned())
}
