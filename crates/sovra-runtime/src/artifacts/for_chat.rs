//! Only current versions whose source chat is in this project. Never send a
//! library dump, the original conversation, previous versions or local paths.
use super::{ArtifactRuntime, COULD_NOT_OPEN};
use serde_json::{Value, json};
use sovra_core::projects::Project;
use std::collections::HashSet;

impl ArtifactRuntime {
    pub(crate) async fn project_items(
        &self,
        project: &Project,
        offset: usize,
        limit: usize,
        excerpt: usize,
    ) -> Result<Vec<Value>, String> {
        let chats: HashSet<_> = project.chats.iter().map(String::as_str).collect();
        let library = self.library().await;
        let library = library.as_ref().ok_or(COULD_NOT_OPEN)?;
        let mut items: Vec<_> = library
            .values()
            .filter(|a| chats.contains(a.source.session_id.as_str()))
            .collect();
        items.sort_unstable_by_key(|a| (std::cmp::Reverse(a.updated_at), &a.id));
        Ok(items
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(|a| {
                let mut entry = json!({"id":a.id,"title":a.title,"kind":a.kind});
                if excerpt > 0 {
                    let end = a.content.floor_char_boundary(excerpt.min(a.content.len()));
                    entry["excerpt"] = json!(&a.content[..end]);
                    entry["more"] = json!(end < a.content.len());
                }
                entry
            })
            .collect())
    }
    pub(crate) async fn project_text(
        &self,
        project: &Project,
        id: &str,
        offset: usize,
    ) -> Result<Value, String> {
        let library = self.library().await;
        let item = library
            .as_ref()
            .ok_or(COULD_NOT_OPEN)?
            .get(id)
            .filter(|a| project.chats.contains(&a.source.session_id))
            .ok_or("Choose saved work in this project.")?;
        let text = &item.content;
        if !text.is_char_boundary(offset) {
            return Err("Use the next offset from the previous page.".into());
        }
        let end = text.floor_char_boundary(text.len().min(offset.saturating_add(8192)));
        Ok(
            json!({"title":item.title,"text":&text[offset..end],"next_offset":(end<text.len()).then_some(end)}),
        )
    }
}
