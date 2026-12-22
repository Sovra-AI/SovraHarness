//! The Projects picker lists saved sessions without opening any of their folders.
//! A link from the project store is only a lookup key, never authority to start.
use super::Actor;
use sovra_core::{
    Command, Event,
    code::board::{folder_name, project_of},
    projects::{ProjectCommand, ProjectEvent},
};

impl Actor {
    pub(super) async fn list_projects(&self) {
        let mut folders: Vec<_> = self
            .book
            .sessions
            .iter()
            .filter(|s| !s.archived)
            .map(project_of)
            .collect();
        folders.sort_by(|a, b| folder_name(a).cmp(folder_name(b)).then_with(|| a.cmp(b)));
        folders.dedup();
        let _ = self
            .events
            .send(Event::Projects(ProjectEvent::CodingProjects(Ok(folders))))
            .await;
    }

    pub(super) async fn open_linked(
        &mut self,
        key: String,
        add_to: Option<String>,
    ) -> Result<(), String> {
        // Only the explicit folder picker can select a new directory. Never
        // recreate a removed directory or revive an archived session via a link.
        let folder = if add_to.is_some() {
            tokio::fs::canonicalize(&key)
                .await
                .map_err(|_| "The folder is unavailable. Choose it again in Projects.")?
                .to_str()
                .ok_or("Choose a folder with a readable name.")?
                .to_owned()
        } else {
            key
        };
        let session = self
            .book
            .sessions
            .iter()
            .find(|s| {
                !s.archived
                    && if add_to.is_some() {
                        s.folder == folder
                    } else {
                        project_of(s) == folder
                    }
            })
            .map(|s| s.id.clone());
        if session.is_none() && add_to.is_none() {
            return Err("No open coding session remains for this link. Return to Projects to unlink it or choose its folder again.".into());
        }
        // Code may not have been visited yet in this run. Publish its session
        // list while the UI is still waiting for the chosen session to open.
        self.tell_sessions().await;
        if let Some(id) = session {
            self.resume(&id).await?;
        } else {
            self.open(folder, None).await?;
        }
        if let Some(id) = add_to {
            // open and resume put the exact session first after a successful save.
            let opened = self
                .book
                .sessions
                .first()
                .ok_or("The coding project did not open.")?;
            let failure = "Code opened, but linking failed. Use Add in Projects and choose the coding project again.";
            self.services
                .project_commands
                .as_ref()
                .ok_or(failure)?
                .try_send(Command::Projects(ProjectCommand::SetCodeLink {
                    id,
                    folder: project_of(opened),
                    linked: true,
                }))
                .map_err(|_| failure)?;
        }
        self.find_engines();
        self.look_at_copies();
        Ok(())
    }
}
