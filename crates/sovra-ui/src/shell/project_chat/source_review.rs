//! Pasting a location only opens the review. Runtime file access starts after
//! the person at this computer confirms the same path and destination.
use super::*;
use crate::remote_control_view::is_remote_input;
use gpui_kit::component::dialog::DialogEntrance;
use sovra_core::projects::Project;
use std::path::PathBuf;

#[derive(Clone)]
struct Review {
    project: String,
    name: String,
    session: String,
    draft: String,
    path: PathBuf,
}

impl Shell {
    pub(super) fn review_source(
        &mut self,
        project: &Project,
        path: Result<PathBuf, &'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if is_remote_input(cx) {
            self.project_draft_notice(
                "Review and add files or folders on your computer. Your message is still here.",
                window,
                cx,
            );
            return;
        }
        let path = match path {
            Ok(path) => path,
            Err(reason) => {
                self.project_draft_notice(reason, window, cx);
                return;
            }
        };
        if window.has_active_dialog(cx) {
            return;
        }
        let review = Review {
            project: project.id.clone(),
            name: project.name.clone(),
            session: self.state.session_id.clone(),
            draft: self.composer_input.read(cx).value().to_string(),
            path,
        };
        let shell = cx.weak_entity();
        window.open_dialog(cx, move |dialog, window, cx| {
            let t = design::tokens(cx);
            let shell = shell.clone();
            let review = review.clone();
            let destination = format!("Project · {}", review.name);
            let location = review.path.display().to_string();
            let confirm = design::primary_button("project-source-confirm", "Add", cx)
                .accessibility_label("Add to this project")
                .on_click(move |_, window, cx| {
                    if is_remote_input(cx) {
                        return;
                    }
                    window.close_dialog(cx);
                    let _ = shell.update(cx, |shell, cx| shell.accept_source(&review, window, cx));
                });
            dialog
                .w(t.layout.dialog_width.to_pixels(window.rem_size()))
                .centered()
                .entrance(DialogEntrance::None)
                .on_ok(|_, _, _| false)
                .title("Add to project?")
                .child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap(t.space.medium)
                        .child(design::paragraph(destination).sovra_text(TextRole::SectionTitle, cx))
                        .child(
                            div()
                                .id("project-source-path")
                                .test_support()
                                .role(Role::Label)
                                .aria_label(location.clone())
                                .min_w_0()
                                .w_full()
                                .overflow_x_scroll()
                                .sovra_surface(Surface::Subtle, cx)
                                .p(t.space.small)
                                .child(location),
                        )
                        .child(design::paragraph("Sovra copies a file or links a folder and scans its contents. Chats in this project can use the results.").sovra_text(TextRole::Body, cx)),
                )
                .footer(
                    h_flex()
                        .w_full()
                        .flex_wrap()
                        .justify_end()
                        .gap(t.space.small)
                        .child(design::button("project-source-cancel", "Cancel", cx)
                            .on_click(|_, window, cx| window.close_dialog(cx)))
                        .child(confirm),
                )
        });
    }

    fn accept_source(&mut self, review: &Review, window: &mut Window, cx: &mut Context<Self>) {
        if !self.state.showing_chat()
            || self.state.session_id != review.session
            || self.composer_input.read(cx).value().as_ref() != review.draft
            || !self
                .state
                .chat_project()
                .is_some_and(|p| p.is_active() && p.id == review.project && p.name == review.name)
        {
            self.skill_menu.notice =
                Some("The chat or draft changed. Check the project and try again.".into());
            cx.notify();
            return;
        }
        self.clear_composer(window, cx);
        self.open_project_sources(cx);
        self.add_to_project(&review.project, vec![review.path.clone()], cx);
    }
}
