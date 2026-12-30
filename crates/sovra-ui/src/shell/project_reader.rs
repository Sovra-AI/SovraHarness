//! Open the in-project reader from the source list or a chat shortcut.
use super::Shell;
use crate::projects_view::MeetingFrom;
use gpui_kit::Context;
use std::path::Path;

impl Shell {
    pub(crate) fn open_project_recordings(&mut self, id: &str, cx: &mut Context<Self>) {
        if self
            .state
            .projects
            .book
            .get(id)
            .is_some_and(sovra_core::projects::Project::is_active)
        {
            self.open_project(id, cx);
            self.projects_view
                .update(cx, |view, cx| view.recordings_now(id, cx));
        }
    }

    pub(crate) fn open_project_artifacts(&mut self, id: &str, cx: &mut Context<Self>) {
        if self
            .state
            .projects
            .book
            .get(id)
            .is_some_and(sovra_core::projects::Project::is_active)
        {
            self.open_project(id, cx);
            self.projects_view
                .update(cx, |view, cx| view.artifacts_now(id, cx));
        }
    }

    pub(crate) fn open_artifact_meeting(
        &mut self,
        id: &str,
        meeting: &str,
        window: &mut gpui_kit::Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .state
            .projects
            .book
            .get(id)
            .is_some_and(|p| p.is_active() && p.meetings.iter().any(|m| m.id == meeting))
        {
            self.open_project(id, cx);
            self.projects_view.update(cx, |view, cx| {
                view.open_library_meeting(MeetingFrom::Page, id, meeting, window, cx);
            });
        }
    }

    pub(crate) fn read_project_source(&mut self, id: &str, path: &Path, cx: &mut Context<Self>) {
        let Some(scope) = self
            .state
            .projects
            .opened()
            .filter(|p| p.id == id && p.sources.iter().any(|s| s.path == path && s.on))
            .map(sovra_core::projects::Project::file_scope)
        else {
            return;
        };
        self.projects_view
            .update(cx, |view, cx| view.read_source(id, scope, path, cx));
        self.reveal_project_tools(cx);
        self.refresh(cx);
    }
}
