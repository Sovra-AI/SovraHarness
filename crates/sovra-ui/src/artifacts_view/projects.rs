//! Project filters, navigation and deliberate grants from the personal library.
use super::*;
use crate::remote_control_view::is_remote_input;
use gpui_kit::{AnyElement, Role};
use sovra_core::{
    artifacts::library::{Destination, Entry},
    projects::{Project, ProjectCommand, RecordingCommand, RecordingSource, SourceKind},
};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Browser {
    pub(super) scope: Option<String>,
    pub(super) section: Option<Section>,
    pub(super) filters: bool,
    choose_scope: bool,
    linking: bool,
    pending: Option<Link>,
    problem: Option<String>,
}

struct Link {
    project: String,
    artifact: String,
    linked: bool,
    sending: bool,
}

impl Browser {
    pub(super) fn reset_scope(&mut self) {
        self.scope = None;
        self.section = None;
        self.choose_scope = false;
    }

    pub(super) fn clear_link(&mut self) {
        self.pending = None;
        self.problem = None;
        self.linking = false;
    }
}

impl ArtifactsView {
    pub(super) fn library_navigation(
        &self,
        names: &[(String, String)],
        counts: &BTreeMap<Section, usize>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let scope = self.projects.scope.as_ref();
        let label = scope.map_or("All projects", |id| {
            names
                .iter()
                .find(|(k, _)| k == id)
                .map_or("Unavailable project", |(_, name)| name)
        });
        let mut row = h_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .flex_wrap()
            .child(
                library_control("library-scope", short(label), cx)
                    .icon(IconName::FolderOpen)
                    .accessibility_label(format!("Filter by project. {label}"))
                    .tooltip(label.to_owned())
                    .selected(self.projects.choose_scope || scope.is_some())
                    .toggled(self.projects.choose_scope || scope.is_some())
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.projects.choose_scope = !view.projects.choose_scope;
                        cx.notify();
                    })),
            )
            .child(
                library_control(
                    "library-all",
                    format!("All ({})", counts.values().sum::<usize>()),
                    cx,
                )
                .selected(self.projects.section.is_none() && !self.has_file_filters())
                .toggled(self.projects.section.is_none() && !self.has_file_filters())
                .on_click(cx.listener(|view, _, _, cx| view.section(None, cx))),
            );
        for (section, id) in [
            (Section::Recordings, "library-recordings"),
            (Section::Files, "library-files"),
            (Section::Notes, "library-notes"),
            (Section::Meetings, "library-meetings"),
            (Section::Saved, "library-saved"),
        ] {
            let count = counts.get(&section).copied().unwrap_or(0);
            if count == 0 && self.projects.section != Some(section) {
                continue;
            }
            row = row.child(
                library_control(id, format!("{} ({count})", section.label()), cx)
                    .selected(self.projects.section == Some(section))
                    .toggled(self.projects.section == Some(section))
                    .on_click(cx.listener(move |view, _, _, cx| view.section(Some(section), cx))),
            );
        }
        row = row.child(
            library_control(
                "library-more",
                if self.has_file_filters() {
                    "Filters on"
                } else {
                    "Sort & filter"
                },
                cx,
            )
            .selected(self.projects.filters || self.has_file_filters())
            .toggled(self.projects.filters || self.has_file_filters())
            .on_click(cx.listener(|view, _, _, cx| {
                view.projects.filters = !view.projects.filters;
                cx.notify();
            })),
        );
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(row)
            .when(self.projects.choose_scope, |panel| {
                panel.child(
                    v_flex()
                        .id("library-project-list")
                        .test_support()
                        .w_full()
                        .min_w_0()
                        .max_h(t.layout.composer_menu_max_height)
                        .overflow_y_scroll()
                        .gap(t.space.compact)
                        .child(
                            library_control("library-scope-all", "All projects", cx)
                                .selected(scope.is_none())
                                .on_click(cx.listener(|view, _, _, cx| view.scope(None, cx))),
                        )
                        .children(names.iter().enumerate().map(|(index, (id, name))| {
                            let project = id.clone();
                            library_control(("library-scope-project", index), short(name), cx)
                                .accessibility_label(format!("Show artifacts in {name}"))
                                .tooltip(name.clone())
                                .selected(scope == Some(id))
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.scope(Some(project.clone()), cx);
                                }))
                        })),
                )
            })
            .into_any_element()
    }

    pub(super) fn has_file_filters(&self) -> bool {
        self.filter.kind.is_some() || self.filter.collection.is_some() || self.filter.favorites_only
    }

    fn section(&mut self, section: Option<Section>, cx: &mut Context<Self>) {
        self.projects.section = section;
        self.projects.choose_scope = false;
        self.filter.kind = None;
        self.filter.collection = None;
        self.filter.favorites_only = false;
        self.page = 0;
        cx.notify();
    }

    fn scope(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        self.projects.scope = id;
        self.section(None, cx);
    }

    pub(super) fn recording_error(message: String, cx: &Context<Self>) -> AnyElement {
        h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap(design::tokens(cx).space.small)
            .child(
                div()
                    .id("library-recording-error")
                    .test_support()
                    .role(Role::Alert)
                    .aria_label(message.clone())
                    .flex_1()
                    .min_w_0()
                    .child(design::paragraph(message)),
            )
            .child(
                library_control("library-retry", "Refresh recordings", cx).on_click(cx.listener(
                    |view, _, _, cx| {
                        view.recording(RecordingCommand::Refresh, cx);
                    },
                )),
            )
            .into_any_element()
    }

    fn recording(&mut self, action: RecordingCommand, cx: &mut Context<Self>) {
        if is_remote_input(cx) {
            self.projects.problem = Some("Use your computer to record or play recordings.".into());
            cx.notify();
            return;
        }
        let _ = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Projects(ProjectCommand::Recording(action)));
    }

    pub(super) fn project_links(&self, a: &Artifact, cx: &Context<Self>) -> AnyElement {
        let Some(shell) = self.shell.upgrade() else {
            return div().into_any_element();
        };
        let state = &shell.read(cx).workspace().projects;
        let active = state.book.active();
        let t = design::tokens(cx);
        if active.is_empty() {
            return div().into_any_element();
        }
        let linked = active
            .iter()
            .filter(|p| p.includes_artifact(a))
            .copied()
            .collect::<Vec<_>>();
        let pending = self
            .projects
            .pending
            .as_ref()
            .filter(|req| req.artifact == a.id);
        let sending = pending.is_some_and(|req| req.sending);
        let mut bar = h_flex().w_full().min_w_0().gap(t.space.compact).flex_wrap();
        for (index, p) in linked.iter().enumerate() {
            let id = p.id.clone();
            bar = bar.child(
                library_control(("artifact-origin", index), short(&p.name), cx)
                    .icon(IconName::FolderOpen)
                    .accessibility_label(format!("Open project {}", p.name))
                    .tooltip(p.name.clone())
                    .on_click(cx.listener(move |view, _, _, cx| view.go_to_project(&id, cx))),
            );
        }
        let can_link = active
            .iter()
            .any(|p| !p.includes_artifact(a) || p.artifact_ids.contains(&a.id));
        if can_link {
            bar = bar.child(
                library_control(
                    "artifact-link-project",
                    if self.projects.linking {
                        "Close"
                    } else if linked.is_empty() {
                        "Add to project"
                    } else {
                        "Manage projects"
                    },
                    cx,
                )
                .icon(IconName::FolderPlus)
                .disabled(sending)
                .on_click(cx.listener(|view, _, _, cx| {
                    let open = !view.projects.linking;
                    view.projects.clear_link();
                    view.projects.linking = open;
                    cx.notify();
                })),
            );
        }
        let mut body = v_flex().w_full().min_w_0().gap(t.space.compact).child(bar);
        if self.projects.linking && can_link {
            let mut list=v_flex().id("artifact-link-picker").test_support().w_full().min_w_0()
                .max_h(t.layout.composer_menu_max_height).overflow_y_scroll().gap(t.space.small)
                .p(t.space.small).sovra_surface(Surface::Subtle,cx)
                .child(design::paragraph("Choose a project. Its chats can use this item and future edits. Your other work stays private."));
            for (index, p) in active.iter().enumerate() {
                let origin = p.chats.contains(&a.source.session_id);
                let present = p.artifact_ids.contains(&a.id);
                let name = p.name.clone();
                let id = p.id.clone();
                let artifact = a.id.clone();
                let action = if present { "Remove link" } else { "Add" };
                let mut line = h_flex()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.small)
                    .flex_wrap()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(design::paragraph(name.clone())),
                    );
                let review = pending.is_some_and(|req| req.project == id && req.linked != present);
                if origin && !present {
                    line = line.child(div().sovra_text(TextRole::Caption, cx).child("Saved here"));
                } else {
                    line = line.child(
                        library_control(("artifact-link-choice", index), action, cx)
                            .disabled(sending || review)
                            .accessibility_label(format!("{action} · {name}"))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.projects.problem = None;
                                view.projects.pending = Some(Link {
                                    project: id.clone(),
                                    artifact: artifact.clone(),
                                    linked: !present,
                                    sending: false,
                                });
                                cx.notify();
                            })),
                    );
                }
                list = list.child(line);
                if review {
                    let target_linked = pending.is_some_and(|req| req.linked);
                    let explanation = if !target_linked && origin {
                        "This item will still appear here through its original chat."
                    } else if !target_linked {
                        "The original stays in Artifacts. Earlier chat replies will stay in the project."
                    } else {
                        "This links one item. No group receives a copy."
                    };
                    let confirm = if sending {
                        "Saving…"
                    } else if !target_linked {
                        "Remove link"
                    } else {
                        "Add to project"
                    };
                    list = list.child(design::paragraph(explanation)).child(
                        h_flex()
                            .w_full()
                            .flex_wrap()
                            .gap(t.space.small)
                            .child(
                                design::primary_button("artifact-link-confirm", confirm, cx)
                                    .disabled(sending)
                                    .accessibility_label(format!("{confirm} · {name}"))
                                    .on_click(cx.listener(|view, _, _, cx| view.submit_link(cx))),
                            )
                            .child(
                                library_control("artifact-link-cancel", "Cancel", cx)
                                    .disabled(sending)
                                    .on_click(cx.listener(|view, _, _, cx| {
                                        view.projects.pending = None;
                                        view.projects.problem = None;
                                        cx.notify();
                                    })),
                            ),
                    );
                }
            }
            body = body.child(list);
        }
        if let Some(message) = &self.projects.problem {
            body = body.child(
                design::paragraph(message.clone())
                    .id("artifact-link-message")
                    .role(Role::Status)
                    .aria_label(message.clone())
                    .test_support(),
            );
        }
        body.into_any_element()
    }

    fn submit_link(&mut self, cx: &mut Context<Self>) {
        let Some(req) = self.projects.pending.as_ref() else {
            return;
        };
        if req.sending || self.open.as_ref() != Some(&req.artifact) {
            return;
        }
        if is_remote_input(cx) {
            self.projects.problem = Some("Confirm project access on your computer.".into());
            cx.notify();
            return;
        }
        let current_present = self.shell.upgrade().is_some_and(|shell| {
            shell
                .read(cx)
                .workspace()
                .projects
                .book
                .get(&req.project)
                .is_some_and(|p| p.artifact_ids.contains(&req.artifact))
        });
        if current_present == req.linked {
            self.projects.pending = None;
            self.projects.problem = Some("This project changed. Choose again.".into());
            cx.notify();
            return;
        }
        let command = ProjectCommand::SetArtifactLink {
            id: req.project.clone(),
            artifact_id: req.artifact.clone(),
            linked: req.linked,
        };
        let sent = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Projects(command))
            .is_ok();
        if let Some(req) = self.projects.pending.as_mut() {
            req.sending = sent;
        }
        if sent {
            self.projects.problem = None;
            self.wait_for_answer(cx);
        } else {
            self.projects.problem = Some("Couldn’t update the project. Try again.".into());
        }
        cx.notify();
    }

    pub(super) fn project_link_timed_out(&mut self) {
        if let Some(req) = self.projects.pending.as_mut()
            && req.sending
        {
            req.sending = false;
            self.projects.problem = Some(
                "Sovra has not confirmed the project link change yet. Check the project and try again."
                    .into(),
            );
        }
    }

    pub(crate) fn project_event(
        &mut self,
        event: &sovra_core::projects::ProjectEvent,
        cx: &mut Context<Self>,
    ) {
        use sovra_core::projects::ProjectEvent;
        let Some(req) = self.projects.pending.as_mut().filter(|r| r.sending) else {
            return;
        };
        match event {
            ProjectEvent::Changed(p) if p.id == req.project && !p.is_active() => {
                self.projects.pending = None;
                self.projects.problem = Some("This project is no longer available.".into());
            }
            ProjectEvent::Changed(p)
                if p.id == req.project && p.artifact_ids.contains(&req.artifact) == req.linked =>
            {
                let verb = if req.linked {
                    "Added to"
                } else {
                    "Removed link to"
                };
                self.projects.problem = Some(format!("{verb} {}.", p.name));
                self.projects.linking = false;
                self.projects.pending = None;
            }
            ProjectEvent::Loaded(_) => {
                req.sending = false;
                self.projects.problem =
                    Some("Projects reloaded. Check the link and try again.".into());
            }
            ProjectEvent::Failed { id, message }
                if id.as_ref().is_none_or(|id| id == &req.project) =>
            {
                req.sending = false;
                self.projects.problem = Some(message.clone());
            }
            _ => return,
        }
        cx.notify();
    }

    fn go_to_project(&self, id: &str, cx: &mut Context<Self>) {
        if let Some(shell) = self.shell.upgrade() {
            shell.update(cx, |shell, cx| shell.open_project_artifacts(id, cx));
        }
    }
}

fn short(name: &str) -> String {
    if name.chars().count() > 18 {
        format!("{}…", name.chars().take(16).collect::<String>())
    } else {
        name.to_owned()
    }
}

pub(super) fn project_caption(
    projects: &[&Project],
    index: usize,
    cx: &Context<ArtifactsView>,
) -> Option<AnyElement> {
    let first = projects.first()?;
    let label = if projects.len() == 1 {
        first.name.clone()
    } else {
        format!("{} +{}", first.name, projects.len() - 1)
    };
    Some(
        div()
            .id(("library-project", index))
            .test_support()
            .role(Role::Label)
            .aria_label(label.clone())
            .w_full()
            .min_w_0()
            .truncate()
            .sovra_text(TextRole::Caption, cx)
            .text_color(cx.theme().link)
            .child(label)
            .into_any_element(),
    )
}

pub(super) fn card(
    entry: Entry<'_>,
    index: usize,
    now: Timestamp,
    read_as: &ReadAs,
    cx: &Context<ArtifactsView>,
) -> AnyElement {
    let t = design::tokens(cx);
    if let Destination::Saved(a) = entry.destination {
        return artifact_card(a, &entry.projects, index, now, read_as, cx).into_any_element();
    }
    let Some(project) = entry.projects.first() else {
        return div().into_any_element();
    };
    let id = project.id.clone();
    let title = entry.title.into_owned();
    let open = library_control(("library-open", index), "Open", cx)
        .accessibility_label(format!("Open {title} in {}", project.name));
    let (icon, description, action, chat_item) = match entry.destination {
        Destination::Saved(_) => unreachable!("saved work uses its original card"),
        Destination::Source(kind, source_index, path) => {
            let path = path.to_owned();
            let (icon, label) = match kind {
                SourceKind::Note => (IconName::StickyNote, "Project note"),
                SourceKind::Folder => (IconName::FolderOpen, "Folder"),
                SourceKind::File => (IconName::FileText, "Document"),
            };
            let media_item = project.sources.get(source_index).map(|src| {
                crate::widgets::media_card::item_from_project_source(
                    &project.id,
                    project.revision,
                    source_index,
                    src,
                    project.updated_at.0,
                )
            });
            (
                icon,
                label.to_owned(),
                open.on_click(cx.listener(move |view, _, _, cx| {
                    if let Some(shell) = view.shell.upgrade() {
                        shell.update(cx, |shell, cx| {
                            shell.open_project(&id, cx);
                            shell.read_project_source(&id, &path, cx);
                        });
                    }
                })),
                media_item,
            )
        }
        Destination::Meeting(meeting) => {
            let meeting = meeting.to_owned();
            (
                IconName::Calendar,
                "Meeting notes".into(),
                open.on_click(cx.listener(move |view, _, window, cx| {
                    if let Some(shell) = view.shell.upgrade() {
                        shell.update(cx, |shell, cx| {
                            shell.open_artifact_meeting(&id, &meeting, window, cx);
                        });
                    }
                })),
                None,
            )
        }
        Destination::Recording(recording) => {
            let icon = match recording.source {
                RecordingSource::Screen => IconName::Video,
                RecordingSource::Microphone => IconName::Mic,
                RecordingSource::System => IconName::Music,
            };
            let name = recording.name.clone();
            let media_item = Some(crate::widgets::media_card::item_from_recording(
                recording,
                &LocalZone::utc(),
            ));
            (
                icon,
                format!("{} · On this computer", recording.size_label()),
                library_control(("library-play", index), "Play", cx)
                    .accessibility_label(format!("Play {title} from {}", project.name))
                    .tooltip("Open in your computer’s media player")
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.recording(
                            RecordingCommand::Open {
                                id: id.clone(),
                                name: name.clone(),
                            },
                            cx,
                        );
                    })),
                media_item,
            )
        }
    };
    let project_id = project.id.clone();
    let show_in_chat_button = chat_item.map(|item| {
        let item_title = item.title.clone();
        library_control(("library-show-in-chat", index), "Show in chat", cx)
            .ghost()
            .accessibility_label(format!("Show {item_title} in chat"))
            .on_click(cx.listener(move |view, _, _, cx| {
                if let Some(shell) = view.shell.upgrade() {
                    shell.update(cx, |shell, cx| {
                        shell.present_media_in_chat(item.clone(), cx);
                    });
                }
            }))
    });
    v_flex()
        .id(("library-item", index))
        .test_support()
        .role(Role::Group)
        .aria_label(format!("{title} · {}", project.name))
        .prefer_width(t.layout.card_min_width)
        .max_w(t.layout.card_max_width)
        .min_w_0()
        .gap(t.space.small)
        .p(t.space.medium)
        .sovra_surface(Surface::Glass, cx)
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .gap(t.space.small)
                .child(Icon::new(icon).text_color(cx.theme().primary))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(design::paragraph(title))
                        .sovra_text(TextRole::SectionTitle, cx),
                ),
        )
        .children(project_caption(&entry.projects, index, cx))
        .child(
            div()
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child(design::paragraph(description)),
        )
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .gap(t.space.compact)
                .child(action)
                .children(show_in_chat_button)
                .child(
                    library_control(("library-project-open", index), "View project", cx)
                        .ghost()
                        .accessibility_label(format!("View project {}", project.name))
                        .on_click(
                            cx.listener(move |view, _, _, cx| view.go_to_project(&project_id, cx)),
                        ),
                ),
        )
        .into_any_element()
}
