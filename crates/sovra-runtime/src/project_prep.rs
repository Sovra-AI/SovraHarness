//! Local, bounded folder lookup followed by public search for a chat project.
//! Neither stage opens a coding session, starts a model, or writes to the project.

use sovra_adk::SearchClient;
use sovra_core::Event;
use sovra_core::code_preparation::{folder_matches, research_notes};
use sovra_core::project_prep::{Action, Outcome, Request, Response};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub(crate) struct Worker {
    home: Option<PathBuf>,
    projects: Option<PathBuf>,
    search: SearchClient,
    events: async_channel::Sender<Event>,
    task: Option<(u64, tokio::task::JoinHandle<()>)>,
}

impl Worker {
    pub(crate) fn new(
        home: Option<PathBuf>,
        projects: Option<PathBuf>,
        search: SearchClient,
        events: async_channel::Sender<Event>,
    ) -> Self {
        Self {
            home,
            projects,
            search,
            events,
            task: None,
        }
    }

    pub(crate) fn run(
        &mut self,
        handle: &tokio::runtime::Handle,
        request: Request,
        web_enabled: bool,
    ) {
        let Request { id, action } = request;
        if action == Action::Cancel && self.task.as_ref().is_none_or(|(last, _)| *last != id) {
            return;
        }
        if let Some((_, task)) = self.task.take() {
            task.abort();
        }
        if action == Action::Cancel {
            return;
        }
        let (home, projects, search, events) = (
            self.home.clone(),
            self.projects.clone(),
            self.search.clone(),
            self.events.clone(),
        );
        let task = handle.spawn(async move {
            let work = prepare(action, home.as_deref(), projects, &search, web_enabled);
            let result = tokio::time::timeout(Duration::from_secs(35), work)
                .await
                .unwrap_or_else(
                    |_| Err("That took too long. Try again or choose a folder.".into()),
                );
            let _ = events
                .send(Event::ProjectPrepared(Response { id, result }))
                .await;
        });
        self.task = Some((id, task));
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        if let Some((_, task)) = self.task.take() {
            task.abort();
        }
    }
}

async fn prepare(
    action: Action,
    home: Option<&Path>,
    projects: Option<PathBuf>,
    search: &SearchClient,
    web_enabled: bool,
) -> Result<Outcome, String> {
    match action {
        Action::Locate(wanted) => locate(home, &wanted).await.map(Outcome::Folders),
        Action::Prepare {
            parent,
            name,
            query,
        } => {
            let parent = match parent {
                Some(path) => existing(Path::new(&path)).await?,
                None => projects.ok_or("Choose a folder to save the project in.")?,
            };
            let folder = suggest(&parent, &name).await?;
            let notes = match query {
                None => String::new(),
                Some(_) if !web_enabled => return Err(
                    "Web search is off. Turn it on in My AIs and Skills, then try again.".into()
                ),
                Some(query) if query.is_empty() => return Err(
                    "What should I look up? Cancel and include a public search topic in your request.".into()
                ),
                Some(query) => {
                    let ranked = search.project_sources(&query).await?;
                    research_notes(&query, &ranked)?
                }
            };
            Ok(Outcome::Ready { folder, notes })
        }
        Action::Cancel => Err("Cancelled".into()),
    }
}

async fn existing(path: &Path) -> Result<PathBuf, String> {
    if path.is_absolute() && tokio::fs::metadata(path).await.is_ok_and(|m| m.is_dir()) {
        Ok(path.to_owned())
    } else {
        Err("That folder isn’t available. Choose a folder on this computer.".into())
    }
}

/// Like the Code start page, never propose an occupied name, even a broken link.
async fn suggest(parent: &Path, name: &str) -> Result<String, String> {
    if !sovra_core::is_project_folder_name(name) {
        return Err("Use a shorter project name without special characters.".into());
    }
    for n in 1..=1000 {
        let candidate = if n == 1 {
            parent.join(name)
        } else {
            parent.join(format!("{name}-{n}"))
        };
        match tokio::fs::symlink_metadata(&candidate).await {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return candidate
                    .into_os_string()
                    .into_string()
                    .map_err(|_| "Choose a folder whose name can be displayed.".to_owned());
            }
            Err(_) => break,
        }
    }
    Err("I couldn’t check that location. Choose a different folder.".into())
}

async fn locate(home: Option<&Path>, wanted: &str) -> Result<Vec<String>, String> {
    let wanted = wanted.trim();
    if wanted.is_empty() || wanted.len() > 4096 {
        return Err("Choose the folder on this computer.".into());
    }
    let path = Path::new(wanted);
    let home = home.ok_or("I couldn’t find your home folder. Choose the folder instead.")?;
    if path.is_absolute() || path.components().count() > 1 {
        let path = if path.is_absolute() {
            path.to_owned()
        } else {
            home.join(path.strip_prefix("~").unwrap_or(path))
        };
        let folder = existing(&path).await?;
        return Ok(folder.to_str().map(str::to_owned).into_iter().collect());
    }
    // Breadth first gives common places priority, with no recursive symlink
    // traversal. Never read file contents or send path names to a search engine.
    let mut queue = VecDeque::from([(home.to_owned(), 0)]);
    let mut hits = Vec::new();
    let mut entries = 0;
    let mut visited = 0;
    'scan: while let Some((directory, depth)) = queue.pop_front() {
        visited += 1;
        if visited > 5000 {
            break;
        }
        let Ok(mut listing) = tokio::fs::read_dir(&directory).await else {
            continue;
        };
        while let Ok(Some(entry)) = listing.next_entry().await {
            entries += 1;
            if entries > 100_000 {
                break 'scan;
            }
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if name.starts_with('.')
                || matches!(
                    name.as_str(),
                    "node_modules"
                        | "target"
                        | "build"
                        | "vendor"
                        | "dist"
                        | "__pycache__"
                        | "Library"
                        | "AppData"
                )
            {
                continue;
            }
            if !entry.file_type().await.is_ok_and(|t| t.is_dir()) {
                continue;
            }
            if folder_matches(wanted, &name)
                && let Some(path) = entry.path().to_str()
            {
                hits.push(path.to_owned());
                if hits.len() == 8 {
                    break 'scan;
                }
            }
            if depth < 4 && queue.len() < 5000 {
                queue.push_back((entry.path(), depth + 1));
            }
        }
    }
    hits.sort();
    Ok(hits)
}

#[cfg(test)]
mod tests;
