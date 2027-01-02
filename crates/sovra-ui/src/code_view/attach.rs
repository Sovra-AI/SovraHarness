//! Pictures and files attached to the next request: pasted into the box, picked
//! with **Attach**, listed above the box with a way to take each back off.

use super::*;
use gpui_kit::ClipboardEntry;
use sovra_core::code::attach::{AttachedItem, CodeAttachment, pasted_name};

/// What a paste attaches: pictures (unless text came with them, which is pasted
/// as text), and files copied in the file manager. Empty for an ordinary paste.
pub(super) fn pasted(item: &ClipboardItem, already: usize) -> Vec<CodeAttachment> {
    let entries = item.entries();
    let mut found = Vec::new();
    for entry in entries {
        if let ClipboardEntry::ExternalPaths(paths) = entry {
            found.extend(paths.paths().iter().filter_map(|path| {
                path.to_str().map(|path| CodeAttachment::File {
                    path: path.to_owned(),
                })
            }));
        }
    }
    if !found.is_empty() {
        return found;
    }
    if entries
        .iter()
        .any(|entry| matches!(entry, ClipboardEntry::String(_)))
    {
        return found;
    }
    for entry in entries {
        if let ClipboardEntry::Image(image) = entry {
            let mime_type = image.format.mime_type();
            if sovra_core::code::attach::image_mime(&format!("x.{}", image.format.extension()))
                .is_none()
            {
                continue;
            }
            found.push(CodeAttachment::Image {
                name: pasted_name(already + found.len() + 1, mime_type),
                mime_type: mime_type.to_owned(),
                data: image.bytes.clone(),
            });
        }
    }
    found
}

impl CodeView {
    /// Opens the computer's file picker and attaches what the person chooses.
    pub(super) fn choose_attachments(
        &mut self,
        session_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if crate::remote_control_view::is_remote_input(cx) {
            self.notice = Some(
                "Files are attached from the computer itself. Type @ and a file name to use a project file."
                    .into(),
            );
            cx.notify();
            return;
        }
        let selection = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Attach".into()),
        });
        let session_id = session_id.to_owned();
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = selection.await else {
                return;
            };
            let _ = this.update_in(cx, |view, _, cx| {
                for path in paths {
                    if let Some(path) = path.to_str() {
                        view.dispatch(
                            CodeCommand::Attach {
                                session_id: session_id.clone(),
                                attachment: CodeAttachment::File {
                                    path: path.to_owned(),
                                },
                            },
                            cx,
                        );
                    }
                }
            });
        })
        .detach();
    }

    /// The attached items, each with a button that takes it off.
    pub(super) fn attached_panel(
        session_id: &str,
        items: &[AttachedItem],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let mut row = h_flex()
            .id("code-attached")
            .test_support()
            .role(Role::Group)
            .aria_label("Attached to your next request")
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap(t.space.compact)
            .px(t.space.small)
            .py(t.space.compact);
        for item in items {
            let (session_id, id) = (session_id.to_owned(), item.id);
            let label = format!(
                "{} · {}",
                item.name,
                if item.picture { "picture" } else { "file" }
            );
            row = row.child(
                h_flex()
                    .id(("code-attached-item", item.id))
                    .test_support()
                    .min_w_0()
                    .min_h(t.cockpit.pill_height)
                    .items_center()
                    .gap(t.space.hair)
                    .pl(t.space.small)
                    // A small pill on the plain button ground, inside the message box.
                    .rounded(t.radius.pill)
                    .bg(cx.theme().button)
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .sovra_text(TextRole::Small, cx)
                            .child(label.clone()),
                    )
                    .child(
                        design::button(("code-unattach", item.id), "", cx)
                            .ghost()
                            .small()
                            .icon(IconName::Close)
                            .accessibility_label(format!("Remove {}", item.name))
                            .tooltip("Take this off the next request")
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.dispatch(
                                    CodeCommand::Unattach {
                                        session_id: session_id.clone(),
                                        id,
                                    },
                                    cx,
                                );
                            })),
                    )
                    .into_any_element(),
            );
        }
        row.into_any_element()
    }
}
