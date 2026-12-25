//! A local reader for project notes and indexed documents. The project owns
//! the grant. The window can only ask for a source in that project.
use std::{path::Path, sync::Arc};

use sovra_core::{
    file_index::{CatalogFilter, CatalogQuery, FileIndex},
    projects::{Project, ProjectSource, SourceKind, SourcePage, SourceView},
};

use super::{Shared, files::Allowed};

const CHANGED: &str =
    "This source changed or was switched off. Check the project’s sources and open it again.";
const WAIT: &str =
    "The file list isn’t ready yet. Check the scan status in Sources, then try again.";
const NO_TEXT: &str = "Sovra couldn’t read text from this file. Check the scan status in Sources.";

impl Shared {
    pub(super) async fn read_source(
        self: &Arc<Self>,
        id: &str,
        path: &Path,
        page: SourcePage,
    ) -> Result<SourceView, String> {
        let book = self.gate.book().await?;
        let project = book.get(id).filter(|p| p.is_active()).ok_or(CHANGED)?;
        let source = project
            .sources
            .iter()
            .find(|s| s.on && s.path == path)
            .ok_or(CHANGED)?;
        let view = match source.kind {
            SourceKind::Note => {
                if page != SourcePage::Open {
                    return Err(CHANGED.into());
                }
                SourceView::Note(self.note_text(project, source).await?)
            }
            SourceKind::Folder | SourceKind::File => {
                let index = self
                    .services
                    .index
                    .clone()
                    .ok_or("File search is unavailable on this computer.")?;
                let snapshot = project.clone();
                let source = source.clone();
                tokio::task::spawn_blocking(move || {
                    indexed(index.as_ref(), &snapshot, &source, page)
                })
                .await
                .map_err(|_| WAIT)??
            }
        };
        // A switch, removal or project deletion while reading revokes the result.
        if self.gate.book().await?.get(id) != Some(project) {
            return Err(CHANGED.into());
        }
        Ok(view)
    }
}

fn indexed(
    index: &dyn FileIndex,
    project: &Project,
    source: &ProjectSource,
    page: SourcePage,
) -> Result<SourceView, String> {
    let path = source.index_path(project).ok_or(CHANGED)?;
    let root = index
        .list()
        .map_err(|_| WAIT)?
        .into_iter()
        .find(|r| r.path == path)
        .ok_or(WAIT)?;
    let allowed = Allowed::one(project.file_scope(), root.id.clone(), root.path);
    let single = source.kind == SourceKind::File;
    let name = source.label();
    let (reference, count) = match page {
        SourcePage::Part { reference, count } => (reference, count),
        SourcePage::Open | SourcePage::More(_) => {
            let cursor = match page {
                SourcePage::More(cursor) if !single && cursor.root_id == root.id => Some(cursor),
                SourcePage::Open => None,
                _ => return Err(CHANGED.into()),
            };
            let query = CatalogQuery {
                filter: CatalogFilter {
                    roots: vec![root.id.clone()],
                    hidden: allowed.hidden(),
                    only_files: single.then(|| (root.id.clone(), vec![name.clone()])),
                    ..Default::default()
                },
                cursor,
                ..Default::default()
            };
            let mut list = index.catalogue(&query).map_err(|_| WAIT)?;
            list.files
                .retain(|entry| allowed.file(&entry.root_id, &entry.path));
            if !single {
                return Ok(SourceView::Folder(Box::new(list)));
            }
            let file = list
                .files
                .iter()
                .find(|file| file.path == name)
                .ok_or(WAIT)?;
            (file.passage_at(0).ok_or(NO_TEXT)?, file.passage_count)
        }
    };
    if reference.root_id != root.id || u64::from(reference.ordinal) >= count {
        return Err(CHANGED.into());
    }
    let passage = index.read(&reference).map_err(|_| CHANGED)?;
    if passage.reference != reference
        || !allowed.file(&root.id, &passage.path)
        || (single && passage.path != name)
    {
        return Err(CHANGED.into());
    }
    Ok(SourceView::Part {
        passage: Box::new(passage),
        count,
    })
}
