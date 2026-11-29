//! Reads a Code session's `OpenCode` agent files before each turn, so an edited
//! `.opencode/agents/build.md` applies to the next request. The scan runs on a
//! blocking worker; parsing and layering are in `sovra_core::code::agent_files`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use sovra_core::code::agent_files::{self, AgentFiles, AgentOverride};

/// Agent files from the global `OpenCode` folder and each project `.opencode` from
/// `root` down to `folder`, layered in that order.
pub(super) async fn read(
    reader: Option<Arc<dyn AgentFiles>>,
    config: Option<PathBuf>,
    root: PathBuf,
    folder: PathBuf,
) -> Vec<AgentOverride> {
    let Some(reader) = reader else {
        return Vec::new();
    };
    let scan = move || {
        let dirs = super::skill_files::project_dirs(&root, &folder);
        let folders = agent_files::agent_folders(config.as_deref().and_then(Path::to_str), &dirs);
        let (agents, skipped) = agent_files::parse_all(&reader.read(&folders));
        for (path, reason) in &skipped {
            tracing::warn!(%path, %reason, "agent file skipped");
        }
        agent_files::layered(agents)
    };
    tokio::task::spawn_blocking(scan).await.unwrap_or_default()
}
