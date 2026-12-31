//! Navigation belongs to the person submitting the composer. Model output,
//! scheduled work and text read from documents never enter this path.
mod source_review;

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
        notice: impl Into<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let notice = notice.into();
        self.skill_menu.notice = Some(notice.clone());
        let session = self.state.session_id.clone();
        let draft = self.composer_input.read(cx).value().to_string();
        cx.defer_in(window, move |shell, _, cx| {
            if shell.state.session_id == session
                && shell.composer_input.read(cx).value().as_ref() == draft
            {
                shell.skill_menu.notice = Some(notice);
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

    pub(crate) fn project_team_command(
        &mut self,
        arguments: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let request = arguments.trim();
        if request.is_empty() {
            self.project_navigation("open agents", window, cx);
            return;
        }
        // A project command addressed to the team still belongs to this
        // computer. In particular, never pass a pasted source path to a model.
        if self.project_navigation(request, window, cx) {
            return;
        }
        if self
            .state
            .file_drafts
            .get(&self.state.session_id)
            .is_some_and(|d| !d.files.is_empty())
        {
            self.project_draft_notice(
                "Send or remove your attachments before asking the team.",
                window,
                cx,
            );
            return;
        }
        if !self.link_project_draft(cx) {
            return;
        }
        if self.state.room.is_ordinary() {
            self.state
                .set_room(sovra_core::teams::TeamRoom::all_helpers());
        }
        self.send_prompt_text(request, window, cx);
        self.clear_composer(window, cx);
    }

    pub(crate) fn project_navigation(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // What was said about an earlier request has been read by now.
        if self.state.chat_project().is_some() && self.state.projects.notice.take().is_some() {
            self.refresh(cx);
        }
        // Only the literal /agents is a project shortcut. /my-ais and the
        // other aliases still lead to model settings.
        let action = if text.trim().eq_ignore_ascii_case("/agents")
            && self
                .skills
                .find("agents")
                .is_some_and(|skill| skill.enabled && skill.builtin)
        {
            Action::Agents
        } else if let Some(action) = project_action(text) {
            action
        } else {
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
            Action::ReviewSource(path) => self.review_source(&project, path, window, cx),
            Action::OpenSource(kind, name) => match project.named_source(&name) {
                Ok(source) if source.kind == kind && source.on => {
                    self.clear_composer(window, cx);
                    self.open_project(id, cx);
                    self.read_project_source(id, &source.path, cx);
                }
                Ok(source) if source.kind != kind => self.project_draft_notice(
                    "That name matches a different kind of item. Check the name under Files and notes.",
                    window,
                    cx,
                ),
                Ok(_) => self.project_draft_notice(
                    "That item is off. Turn it on under Files and notes first.",
                    window,
                    cx,
                ),
                Err(error) => self.skill_menu.notice = Some(error.to_string()),
            },
            Action::Draft(prefix) => {
                self.fill_composer_draft(prefix, window, cx);
                // The request has been taken. What waits now is only its beginning.
                let free = crate::remote_control_view::is_remote_input(cx);
                self.phone_words.put(&self.state.session_id, prefix, free);
                self.return_to_message_box(window, cx);
                self.project_draft_notice(
                    sovra_core::projects::draft_hint(prefix),
                    window,
                    cx,
                );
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
            Action::Recordings => {
                self.clear_composer(window, cx);
                self.open_project_recordings(id, cx);
            }
            Action::Artifact(name) => {
                let key = name.to_lowercase();
                let matched = unique(
                    self.state
                        .artifacts
                        .artifacts
                        .iter()
                        .filter(|a| project.includes_artifact(a) && a.title.to_lowercase() == key)
                        .map(|a| a.id.clone()),
                );
                if let Some(item) = matched {
                    self.clear_composer(window, cx);
                    if self.state.artifacts.get(&item).is_some_and(|a| {
                        !a.kind.previews_as_source()
                            && a.kind != sovra_core::artifacts::ArtifactKind::Screen
                    }) {
                        self.reveal_project_tools(cx);
                        self.projects_view.update(cx, |view, cx| {
                            view.read_project_artifact(&project.id, &item, cx);
                        });
                    } else {
                        self.open_artifact(&item, cx);
                    }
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
