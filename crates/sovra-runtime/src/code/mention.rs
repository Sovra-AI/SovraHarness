//! `@path` mentions in a request: the files and folders they name go to the model
//! after the request, as `OpenCode` attaches them. Only what the session's read
//! rules allow is attached; a mention that names nothing readable (a skill, a
//! missing file) is left as the words it was.

use std::sync::Arc;

use sovra_core::code::mention::{
    MAX_ATTACHED_BYTES, agent_block, directory_block, file_block, mentions, slice_lines,
};
use sovra_core::code::{ProjectFileError, ProjectPath, readable, resolve};

use super::turn::{Access, blocking_typed};

impl Access {
    /// One attachment block per readable mention, within the size budget.
    pub(super) async fn attach_mentions(&self, prompt: &str) -> Vec<String> {
        let mut blocks = Vec::new();
        let mut budget = MAX_ATTACHED_BYTES;
        let (rules, context) = (self.rules(), self.context());
        let agents = self.shared.registry();
        for mention in mentions(prompt) {
            // `@docs` naming a subagent hands it the work, before any file of that name.
            if mention.lines.is_none()
                && self.agent.is_none()
                && agents.subagent(&mention.path).is_ok()
            {
                blocks.push(agent_block(mention.path.trim()));
                continue;
            }
            let ProjectPath::Inside(relative) = resolve(&self.shared.root, &mention.path) else {
                continue;
            };
            if !readable(&rules, context, &relative) {
                continue;
            }
            let (files, root, path) = (
                Arc::clone(&self.files),
                self.shared.root.clone(),
                relative.clone(),
            );
            let block = match blocking_typed(move || files.read_text(&root, &path)).await {
                Ok(Ok(text)) => {
                    let text = mention
                        .lines
                        .map_or(text.clone(), |lines| slice_lines(&text, lines));
                    let name = relative.rsplit('/').next().unwrap_or(&relative);
                    file_block(name, &text)
                }
                Ok(Err(ProjectFileError::IsFolder(_))) => {
                    let (files, root, path) = (
                        Arc::clone(&self.files),
                        self.shared.root.clone(),
                        relative.clone(),
                    );
                    let Ok(Ok(listed)) = blocking_typed(move || files.list(&root, &path)).await
                    else {
                        continue;
                    };
                    let entries: Vec<(String, bool)> = listed
                        .items
                        .into_iter()
                        .filter(|entry| readable(&rules, context, &entry.path))
                        .map(|entry| {
                            let name = entry.path.rsplit('/').next().unwrap_or(&entry.path);
                            (name.to_owned(), entry.is_folder)
                        })
                        .collect();
                    let absolute = format!("{}/{relative}", self.shared.root.trim_end_matches('/'));
                    directory_block(&absolute, &entries)
                }
                _ => continue,
            };
            if block.len() > budget {
                tracing::info!(path = %relative, "Mentioned file left out: over the attachment budget");
                continue;
            }
            budget -= block.len();
            blocks.push(block);
        }
        blocks
    }
}
