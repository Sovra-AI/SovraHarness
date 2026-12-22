//! One review at a time. A refresh can never cancel an in-flight write.
//! Progress goes through Events so the desktop and paired devices see the same steps.
use super::{Actor, CodeEvent, Event, git};
use sovra_core::code::{
    board::project_of,
    integration::{Action, Phase, Report, Request},
    projects,
};
use std::{path::Path, sync::Arc};

pub(super) struct Job {
    project: String,
    pub(super) writing: bool,
    pub(super) task: tokio::task::JoinHandle<()>,
}

impl Actor {
    pub(super) fn updating(&self, folder: &str) -> bool {
        self.integrating.as_ref().is_some_and(|job| {
            job.writing && !job.task.is_finished() && projects::same(folder, &job.project)
        })
    }

    pub(super) fn integration_busy(&self, id: &str) -> bool {
        self.book
            .sessions
            .iter()
            .find(|s| s.id == id)
            .is_some_and(|s| self.updating(&project_of(s)) || self.updating(&s.folder))
    }

    fn review_problem(&self, request: &Request) -> Option<&'static str> {
        if self
            .integrating
            .as_ref()
            .is_some_and(|job| !job.task.is_finished())
        {
            return Some(
                "Another Git check or update is running. Wait for it to finish, then review again.",
            );
        }
        if !self
            .events
            .with_board(|board| request.reviewed(board.integration.as_deref()))
        {
            return Some("Review the latest commits again before continuing.");
        }
        let project = &request.project;
        let known = self
            .book
            .sessions
            .iter()
            .any(|s| !s.archived && project_of(s) == *project)
            || self
                .projects
                .as_ref()
                .is_some_and(|p| p.choice.known.contains(project));
        if !known {
            return Some("Open this project in Code before checking Git.");
        }
        if matches!(request.action, Action::Merge | Action::Pull) {
            let busy = self.book.sessions.iter().any(|s| {
                (projects::same(&project_of(s), project) || projects::same(&s.folder, project))
                    && (self.busy(&s.id)
                        || self
                            .git
                            .get(&s.id)
                            .is_some_and(|g| !g.refresh && !g.task.is_finished()))
            });
            if busy || self.events.with_board(|board| board.folder_in_use(project)) {
                return Some(
                    "A helper or Git is still working in this project. Wait for it to finish, then review again.",
                );
            }
        }
        None
    }

    pub(super) fn integrate(&mut self, request: Request) {
        let mut report = Report::start(&request);
        let events = self.events.clone();
        let publish = move |report: &Report| {
            let _ = events.try_send(Event::Code(CodeEvent::Integration(Arc::new(
                report.clone(),
            ))));
        };
        if let Some(reason) = self.review_problem(&request) {
            report.finish(Phase::Blocked, reason);
            publish(&report);
            return;
        }
        publish(&report);
        let writing = matches!(request.action, Action::Merge | Action::Pull);
        let project = request.project.clone();
        let refresh: Vec<_> = self
            .book
            .sessions
            .iter()
            .filter(|s| !s.archived && project_of(s) == project)
            .map(|s| (s.id.clone(), s.folder.clone()))
            .collect();
        let events = self.events.clone();
        let task = self.spawner.spawn(async move {
            let path = Path::new(&request.project);
            if let Err(message) = git::merge::run(path, &request, &mut report, &publish).await {
                report.finish(Phase::Blocked, message);
            }
            publish(&report);
            if writing {
                // Branch indicators and the worktree's “ready to bring in” badge
                // must reflect the result even if the person left the Git page.
                let mut others = Vec::new();
                for (session_id, folder) in refresh {
                    if !projects::same(&folder, &request.project) {
                        others.push((session_id.clone(), std::path::PathBuf::from(&folder)));
                    }
                    if let Ok(status) = git::checkout_status(Path::new(&folder)).await {
                        let _ = events.try_send(Event::Code(CodeEvent::Git { session_id, status }));
                    }
                }
                super::agents::tell_behind(&events, others, path).await;
            }
        });
        self.integrating = Some(Job {
            project,
            writing,
            task,
        });
    }
}
