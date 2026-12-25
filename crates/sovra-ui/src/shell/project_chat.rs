//! Navigation belongs to the person submitting the composer. Model output,
//! scheduled work and text read from documents never enter this path.
use super::*;
use sovra_core::projects::{
    ProjectAction as Action, ProjectCommand, RecordingCommand, project_action,
};

fn unique(mut ids: impl Iterator<Item = String>) -> Option<String> {
    let id = ids.next()?;
    ids.next().is_none().then_some(id)
}

impl Shell {
    // Said at once for a phone that waits for its answer, and again after the
    // input's Change event, which clears notices for the old text.
    pub(crate) fn project_draft_notice(
        &mut self,
        notice: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.skill_menu.notice = Some(notice.into());
        let session = self.state.session_id.clone();
        let draft = self.composer_input.read(cx).value().to_string();
        cx.defer_in(window, move |shell, _, cx| {
            if shell.state.session_id == session
                && shell.composer_input.read(cx).value().as_ref() == draft
            {
                shell.skill_menu.notice = Some(notice.into());
                cx.notify();
            }
        });
    }

    pub(crate) fn project_chat_help(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = "What can I do in this project?";
        if self.state.is_local_project_request(prompt) {
            self.send_prompt_text(prompt, window, cx);
        }
    }

    pub(super) fn project_navigation(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(action) = project_action(text) else {
            return false;
        };
        let Some(project) = self.state.chat_project().filter(|p| p.is_active()).cloned() else {
            return false;
        };
        let id = &project.id;
        if self
            .state
            .file_drafts
            .get(&self.state.session_id)
            .is_some_and(|d| !d.files.is_empty())
        {
            self.skill_menu.notice = Some(
                "Finish sending or remove your attachments first. Your message is still here."
                    .into(),
            );
            cx.notify();
            return true;
        }
        match action {
            Action::Draft(prefix) => {
                self.fill_composer_draft(prefix, window, cx);
                // The request has been taken. What waits now is only its beginning.
                let free = crate::remote_control_view::is_remote_input(cx);
                self.phone_words.put(&self.state.session_id, prefix, free);
                self.composer_input
                    .read(cx)
                    .focus_handle(cx)
                    .focus(window, cx);
            }
            Action::StopRecording => {
                if !crate::remote_control_view::is_remote_input(cx)
                    && self
                        .state
                        .projects
                        .recording
                        .as_ref()
                        .is_some_and(|s| s.id == *id && s.phase.active())
                {
                    self.clear_composer(window, cx);
                    self.project_command(ProjectCommand::Recording(RecordingCommand::Stop), cx);
                } else {
                    self.skill_menu.notice = Some(
                        "Check the recording bar on this computer to stop a recording.".into(),
                    );
                }
            }
            Action::NewChat => {
                self.clear_composer(window, cx);
                self.start_project_chat(id, window, cx);
            }
            Action::Artifact(name) => {
                let key = name.to_lowercase();
                let matched = unique(
                    self.state
                        .artifacts
                        .artifacts
                        .iter()
                        .filter(|a| {
                            project.chats.contains(&a.source.session_id)
                                && a.title.to_lowercase() == key
                        })
                        .map(|a| a.id.clone()),
                );
                if let Some(item) = matched {
                    self.clear_composer(window, cx);
                    self.open_artifact(&item, cx);
                } else {
                    self.skill_menu.notice=Some("I couldn’t find just one saved item with that title. Try “Show artifacts”.".into());
                }
            }
            Action::OpenChat(name) => {
                let key = name.to_lowercase();
                let matched = unique(
                    self.state
                        .threads
                        .iter()
                        .filter(|t| {
                            project.chats.contains(&t.id)
                                && t.is_active()
                                && t.title.to_lowercase() == key
                        })
                        .map(|t| t.id.clone()),
                );
                if let Some(item) = matched {
                    self.clear_composer(window, cx);
                    self.select_thread(&item, cx);
                } else {
                    self.skill_menu.notice = Some(
                        "I couldn’t find just one chat with that title. Try “Show chats”.".into(),
                    );
                }
            }
            Action::Delete | Action::Remove(_) => {
                let key = if let Action::Remove(ref name) = action {
                    match project.named_source(name) {
                        Ok(source) => PendingDelete::project_thing(id, &source.path),
                        Err(error) => {
                            self.skill_menu.notice = Some(error.to_string());
                            cx.notify();
                            return true;
                        }
                    }
                } else {
                    PendingDelete::project(id)
                };
                self.clear_composer(window, cx);
                self.open_project(id, cx);
                self.projects_view.update(cx, |view, cx| {
                    view.review_removal(id, action == Action::Delete, cx);
                });
                // Repeated chat commands never count as the confirming click.
                self.forget_pending_delete(cx);
                self.confirm_delete(key, cx);
            }
            other => {
                self.clear_composer(window, cx);
                self.open_project(id, cx);
                self.projects_view.update(cx, |view, cx| {
                    view.open_from_chat(&project, other, window, cx);
                });
            }
        }
        cx.notify();
        true
    }
}
