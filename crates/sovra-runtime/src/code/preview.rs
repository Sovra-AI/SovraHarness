//! One private screenshot destination for one running turn. Only the producer
//! chooses when a visual milestone is worth capturing. Sampling coalesces saves.
use std::future::Future;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime};

use base64::Engine as _;
use sha2::{Digest as _, Sha256};
use sovra_core::Event;
use sovra_core::artifacts::{ArtifactDraft, ArtifactKind, ArtifactSource};
use sovra_core::code::{CodeEvent, ProjectFiles};

use super::{Actor, Events, turn::Shared};
use crate::artifacts::ArtifactRuntime;

pub(super) struct Preview {
    dir: tempfile::TempDir,
    files: Arc<dyn ProjectFiles>,
    library: ArtifactRuntime,
    stamp: Option<(SystemTime, u64)>,
    digest: Option<[u8; 32]>,
    saved: Option<(String, sovra_core::Timestamp)>,
    caption: Option<String>,
    revision: u64,
    problem: Option<&'static str>,
}

impl Actor {
    pub(super) async fn turn_preview(&self) -> Option<Preview> {
        let library = self.services.results.clone()?;
        let files = self.config.as_ref()?.files.clone()?;
        let dir = tokio::task::spawn_blocking(|| {
            tempfile::Builder::new().prefix("sovra-preview-").tempdir()
        })
        .await
        .ok()?
        .ok()?;
        Some(Preview {
            dir,
            files,
            library,
            stamp: None,
            digest: None,
            saved: None,
            caption: None,
            revision: 0,
            problem: None,
        })
    }
}

impl Preview {
    pub(super) fn instruction(&self) -> String {
        format!(
            "For work with a visible result, send the person a picture while you work. Capture the actual project page after it renders with the browser or test tools available, or use the generated image itself. Save a PNG at {} as soon as there is a useful first view. Replace it after meaningful visible changes and at the end. Aim for a legible viewport around 960 pixels wide. Use the existing tool permissions. Capture only the requested output, never the desktop or unrelated tabs. Skip captures for work without a visual result. If capture fails, explain why. A localhost address alone cannot show the result on a paired phone.",
            self.dir.path().join("preview.png").display()
        )
    }

    /// An external engine can write its output through a shell command. The
    /// completed shadow snapshot identifies those files without scanning a LAN
    /// address or guessing which application the person wants to show.
    pub(super) async fn after_commands(&mut self, shared: &Shared, events: &Events, data: &Path) {
        if self.stamp.is_some() {
            return;
        }
        let paths = changed_paths(shared, data).await;
        if !paths.iter().any(|path| visual_path(path)) {
            return;
        }
        for path in paths.iter().filter(|path| visual_path(path)) {
            shared.wrote_result(path);
        }
        self.publish(shared, events).await;
    }

    async fn pixels(&mut self) -> Option<(ArtifactKind, String, String)> {
        let root = self.dir.path().to_owned();
        let Ok(meta) = tokio::fs::symlink_metadata(root.join("preview.png")).await else {
            return None;
        };
        let stamp = (meta.modified().ok()?, meta.len());
        if self.stamp == Some(stamp) {
            return None;
        }
        if !meta.is_file() || meta.len() > 8 * 1024 * 1024 {
            self.problem = Some("The preview needs a PNG file smaller than 8 MB.");
            return None;
        }
        let files = self.files.clone();
        let Some(content) =
            tokio::task::spawn_blocking(move || picture(files.as_ref(), &root, "preview.png"))
                .await
                .ok()
                .flatten()
        else {
            self.problem =
                Some("Sovra couldn't read the preview picture. Try saving a smaller PNG.");
            return None;
        };
        self.problem = None;
        self.stamp = Some(stamp);
        Some((ArtifactKind::Picture, "svg".into(), content))
    }

    async fn publish(&mut self, shared: &Shared, events: &Events) {
        let revision = shared.visual_revision.load(Ordering::Acquire);
        let update = if let Some(pixels) = self.pixels().await {
            Some(pixels)
        } else if self.stamp.is_none() && revision != self.revision {
            let files = self.files.clone();
            let root = shared.root.clone();
            let mut paths = shared.result_paths();
            let previous = self.library.site_paths(&shared.session_id).await;
            if paths.iter().any(|path| previous.contains(path)) {
                paths.extend(previous);
                paths.sort();
                paths.dedup();
            }
            self.revision = revision;
            tokio::task::spawn_blocking(move || static_result(files.as_ref(), &root, &paths))
                .await
                .ok()
                .flatten()
        } else {
            None
        };
        let Some((kind, language, content)) = update else {
            return;
        };
        let digest = Sha256::digest(content.as_bytes()).into();
        if self.digest == Some(digest) {
            return;
        }
        let title = self
            .caption
            .get_or_insert_with(|| {
                let transcript = events.transcript(&shared.session_id, None);
                format!(
                    "Visual preview · step {}",
                    transcript.removed_entries + transcript.entries.len() + 1
                )
            })
            .clone();
        let draft = ArtifactDraft {
            title: title.clone(),
            kind,
            language,
            content,
            source: ArtifactSource {
                session_id: shared.session_id.clone(),
                author: "Sovra".into(),
                message_id: sovra_core::artifacts::CODE_PREVIEW_MESSAGE.into(),
                ..Default::default()
            },
        };
        let saved = match self
            .library
            .save_code_preview(draft, self.saved.as_ref())
            .await
        {
            Ok(saved) => saved,
            Err(error) => {
                self.stamp = None;
                self.revision = 0;
                self.problem = Some("Sovra couldn't save the preview to this conversation.");
                tracing::warn!(%error, "could not save visual progress");
                return;
            }
        };
        if self.saved.is_none() {
            let _ = events.try_send(Event::Code(CodeEvent::Notice {
                session_id: shared.session_id.clone(),
                text: title,
            }));
        }
        self.saved = Some(saved);
        self.problem = None;
        self.digest = Some(digest);
    }
}

fn picture(files: &dyn ProjectFiles, root: &Path, path: &str) -> Option<String> {
    let image = files
        .read_media(root.to_str()?, path)
        .ok()?
        .images
        .into_iter()
        .next()?;
    let png = image.data;
    if image.mime_type != "image/png"
        || png.len() > 4 * 1024 * 1024
        || !png.starts_with(b"\x89PNG\r\n\x1a\n")
    {
        return None;
    }
    let width = u32::from_be_bytes(png.get(16..20)?.try_into().ok()?);
    let height = u32::from_be_bytes(png.get(20..24)?.try_into().ok()?);
    let data = base64::engine::general_purpose::STANDARD.encode(png);
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {height}" width="100%" height="100%"><image width="{width}" height="{height}" href="data:image/png;base64,{data}"/></svg>"#
    );
    Some(svg)
}

pub(super) async fn changed_paths(shared: &Shared, data: &Path) -> Vec<String> {
    let mut paths = shared.result_paths();
    if let Some((before, after)) = shared.result_trees()
        && before != after
        && let Ok(changed) = super::shadow::Shadow::new(data, Path::new(&shared.root))
            .changed_paths(&before, &after)
            .await
    {
        paths.extend(changed);
    }
    paths.sort();
    paths.dedup();
    paths
}

pub(super) fn visual_path(path: &str) -> bool {
    matches!(
        extension(path).as_str(),
        "html" | "htm" | "css" | "svg" | "png" | "jpg" | "jpeg" | "webp"
    )
}

fn extension(path: &str) -> String {
    Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn static_result(
    files: &dyn ProjectFiles,
    root: &str,
    paths: &[String],
) -> Option<(ArtifactKind, String, String)> {
    let visible = paths
        .iter()
        .filter(|path| !sovra_core::code::is_hidden(path) && visual_path(path));
    let mut workspace = sovra_core::CodeWorkspace::default();
    let mut pictures = Vec::new();
    for path in visible {
        if matches!(extension(path).as_str(), "png" | "jpg" | "jpeg" | "webp") {
            pictures.push(path);
            continue;
        }
        let text = files.read_text(root, path).ok()?;
        workspace.write(path, &text).ok()?;
    }
    if workspace.is_empty()
        && let [path] = pictures.as_slice()
    {
        return Some((
            ArtifactKind::Picture,
            "svg".into(),
            picture(files, Path::new(root), path)?,
        ));
    }
    let result = sovra_core::package_code(&workspace, "Page preview")
        .ok()?
        .into_iter()
        .find(|item| {
            matches!(
                item.kind,
                ArtifactKind::Webpage | ArtifactKind::Project | ArtifactKind::Picture
            )
        })?;
    match result.kind {
        ArtifactKind::Webpage | ArtifactKind::Project => {
            Some((result.kind, result.language, result.content))
        }
        ArtifactKind::Picture => {
            let path = workspace
                .list()
                .into_iter()
                .find(|path| extension(path) == "svg")?;
            Some((
                ArtifactKind::Picture,
                "svg".into(),
                picture(files, Path::new(root), &path)?,
            ))
        }
        _ => None,
    }
}

pub(super) async fn during<T>(
    preview: &mut Option<Preview>,
    shared: &Shared,
    events: &Events,
    run: impl Future<Output = T>,
) -> T {
    let Some(preview) = preview else {
        return run.await;
    };
    let (finished, mut stop) = tokio::sync::oneshot::channel();
    let work = async {
        let result = run.await;
        let _ = finished.send(());
        result
    };
    let observe = async {
        let mut tick = tokio::time::interval(Duration::from_secs(5));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                biased;
                _ = &mut stop => break,
                _ = tick.tick() => preview.publish(shared, events).await,
            }
        }
        preview.publish(shared, events).await;
        if let Some(problem) = preview.problem {
            let _ = events.try_send(Event::Code(CodeEvent::Notice {
                session_id: shared.session_id.clone(),
                text: problem.into(),
            }));
        }
    };
    let (result, ()) = tokio::join!(work, observe);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::code::turn::tests::Memory;

    #[tokio::test]
    async fn phone_can_fetch_a_frame_before_the_turn_finishes() {
        let mem = Arc::new(Memory::default());
        let dir = tempfile::tempdir().unwrap();
        let (sender, receiver) = async_channel::unbounded();
        let library = ArtifactRuntime::new(None, sender.clone(), dir.path().into(), None);
        let events = Events::from(sender);
        let shared = Shared::new("live", "/project", sovra_core::code::PermissionMode::Manual);
        let mut preview = Some(Preview {
            dir,
            files: mem.clone(),
            library: library.clone(),
            stamp: None,
            digest: None,
            saved: None,
            caption: None,
            revision: 0,
            problem: None,
        });
        let run = async {
            mem.seed("index.html", "<h1>Under construction</h1>");
            shared.wrote_result("index.html");
            loop {
                if let Event::Code(CodeEvent::Notice { .. }) = receiver.recv().await.unwrap() {
                    break;
                }
            }
            let rows = library.phone_outputs("live").await.unwrap();
            let first = &rows["previews"][0];
            let id = first["id"].as_str().unwrap();
            let version = first["updated_at_ms"].as_i64().unwrap();
            let frame = library
                .phone_output("live", id, version, 0)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(frame["text"], "<h1>Under construction</h1>");
            mem.seed("index.html", "<h1>Open</h1>");
            shared.wrote_result("index.html");
        };
        tokio::time::timeout(
            Duration::from_secs(10),
            during(&mut preview, &shared, &events, run),
        )
        .await
        .unwrap();
        let (id, version) = preview.unwrap().saved.unwrap();
        let final_frame = library
            .phone_output("live", &id, version.0, 0)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(final_frame["text"], "<h1>Open</h1>");
    }

    #[tokio::test]
    async fn visual_edits_update_one_frame_and_other_work_stays_quiet() {
        let mem = Arc::new(Memory::default());
        let dir = tempfile::tempdir().unwrap();
        let (sender, _events) = async_channel::unbounded();
        let library = ArtifactRuntime::new(None, sender.clone(), dir.path().into(), None);
        let events = Events::from(sender);
        let shared = Shared::new("mine", "/project", sovra_core::code::PermissionMode::Manual);
        let mut preview = Preview {
            dir,
            files: mem.clone(),
            library: library.clone(),
            stamp: None,
            digest: None,
            saved: None,
            caption: None,
            revision: 0,
            problem: None,
        };
        shared.wrote_result("backend.rs");
        preview.publish(&shared, &events).await;
        assert!(preview.saved.is_none());
        mem.seed("index.html", "<h1>First</h1>");
        shared.wrote_result("index.html");
        preview.publish(&shared, &events).await;
        let (id, first) = preview.saved.clone().unwrap();
        shared.wrote_result("index.html");
        preview.publish(&shared, &events).await;
        assert_eq!(preview.saved.as_ref().unwrap().1, first);

        mem.seed("index.html", "<h1>Second</h1>");
        shared.wrote_result("index.html");
        preview.publish(&shared, &events).await;
        let (latest, version) = preview.saved.as_ref().unwrap();
        assert_eq!(latest, &id);
        assert!(version > &first);
        assert!(
            library
                .phone_output("mine", &id, first.0, 0)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            library
                .phone_output("other", &id, version.0, 0)
                .await
                .unwrap()
                .is_none()
        );
        let result = library
            .phone_output("mine", &id, version.0, 0)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(result["text"], "<h1>Second</h1>");
        let rows = library.phone_outputs("mine").await.unwrap();
        assert_eq!(rows["previews"].as_array().unwrap().len(), 1);
        assert_eq!(rows["previews"][0]["kind"], "preview_html");
        assert_eq!(events.transcript("mine", None).entries.len(), 1);
    }
}
