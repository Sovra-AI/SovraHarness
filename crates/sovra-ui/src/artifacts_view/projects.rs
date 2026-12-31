//! Project filters, navigation and deliberate grants from the personal library.
use super::*;
use crate::design::library::{comes_into_sight, tab};
use crate::remote_control_view::is_remote_input;
use gpui_kit::{AnyElement, Role, ScrollHandle};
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
    pub(super) choose_scope: bool,
    linking: bool,
    /// Where the list of projects to link to is scrolled to.
    links: ScrollHandle,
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

    /// Closes what the bar opened. Says whether anything was open.
    pub(super) fn close_panels(&mut self) -> bool {
        std::mem::take(&mut self.filters) | std::mem::take(&mut self.choose_scope)
    }

    pub(super) fn clear_link(&mut self) {
        self.pending = None;
        self.problem = None;
        self.linking = false;
    }
}

/// A button that notes where it is, for the panel that opens there.
fn opens_at(spot: &design::Spot, button: gpui_kit::component::button::Button) -> gpui_kit::Div {
    div()
        .relative()
        .flex_shrink_0()
        .child(spot.probe())
        .child(button)
}

impl ArtifactsView {
    /// The tabs, and the buttons that open a panel.
    pub(super) fn library_navigation(
        &self,
        names: &[(String, String)],
        counts: &BTreeMap<Section, usize>,
        with_projects: bool,
        total: usize,
        cx: &Context<Self>,
    ) -> (AnyElement, AnyElement) {
        let t = design::tokens(cx);
        let scope = self.projects.scope.as_ref();
        let label = scope.map_or("All projects", |id| {
            names
                .iter()
                .find(|(k, _)| k == id)
                .map_or("Unavailable project", |(_, name)| name)
        });
        let shows_all = self.projects.section.is_none() && !self.has_file_filters();
        let everything = if with_projects {
            counts.values().sum::<usize>()
        } else {
            total
        };
        let mut tabs = h_flex()
            .id("library-tabs")
            .test_support()
            .min_w_0()
            .flex_wrap()
            .gap(t.space.compact)
            .child(
                tab("library-all", format!("All ({everything})"), shows_all, cx)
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
            if !with_projects || (count == 0 && self.projects.section != Some(section)) {
                continue;
            }
            tabs = tabs.child(
                tab(
                    id,
                    format!("{} ({count})", section.label()),
                    self.projects.section == Some(section),
                    cx,
                )
                .on_click(cx.listener(move |view, _, _, cx| view.section(Some(section), cx))),
            );
        }
        let choosing = self.projects.choose_scope || scope.is_some();
        let sorting = self.projects.filters || self.has_file_filters();
        let tools = h_flex()
            .min_w_0()
            .flex_wrap()
            .gap(t.space.compact)
            .children(with_projects.then(|| {
                let scope = tab("library-scope", short(label), choosing, cx)
                    .icon(IconName::FolderOpen)
                    .accessibility_label(format!("Filter by project. {label}"))
                    .tooltip(label.to_owned())
                    .track_focus(&self.bar.scope_button)
                    .on_click(cx.listener(|view, _, window, cx| {
                        if view.projects.choose_scope {
                            view.leave_panel(window, cx);
                        } else {
                            view.enter_panel(window, cx);
                            view.projects.choose_scope = true;
                            view.projects.filters = false;
                        }
                        cx.notify();
                    }));
                opens_at(&self.bar.scope_at, scope)
            }))
            .child(opens_at(
                &self.bar.filters_at,
                tab(
                    "library-more",
                    if self.has_file_filters() {
                        "Filters on"
                    } else {
                        "Sort and filter"
                    },
                    sorting,
                    cx,
                )
                .icon(IconName::SlidersHorizontal)
                .track_focus(&self.bar.filters_button)
                .on_click(cx.listener(|view, _, window, cx| {
                    if view.projects.filters {
                        view.leave_panel(window, cx);
                    } else {
                        view.enter_panel(window, cx);
                        view.projects.filters = true;
                        view.projects.choose_scope = false;
                    }
                    cx.notify();
                })),
            ));
        (tabs.into_any_element(), tools.into_any_element())
    }

    /// The projects the list can be narrowed to, while they are asked for.
    pub(super) fn scope_panel(
        &self,
        names: &[(String, String)],
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if !self.projects.choose_scope {
            return None;
        }
        let scope = self.projects.scope.as_ref();
        let list = v_flex()
            .w_full()
            .min_w_0()
            .items_start()
            .gap(design::tokens(cx).space.compact)
            .child(
                library_control("library-scope-all", "All projects", cx)
                    .selected(scope.is_none())
                    .on_click(cx.listener(|view, _, _, cx| view.scope(None, cx)))
                    .map(design::in_sight),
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
                    .map(design::in_sight)
            }));
        let at = &self.bar.scope_at;
        Some(self.glass_panel("library-project-list", "Projects", at, list, window, cx))
    }

    /// Everything that narrows or orders the list, behind **Sort and filter**.
    pub(super) fn filter_panel(
        &self,
        collections: BTreeMap<String, usize>,
        kind_counts: Vec<(ArtifactKind, usize)>,
        with_projects: bool,
        total: usize,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let group = |words: &'static str, choices: Vec<gpui_kit::component::button::Button>| {
            v_flex()
                .w_full()
                .min_w_0()
                .gap(t.space.compact)
                .child(
                    div()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(words),
                )
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .gap(t.space.compact)
                        .children(choices.into_iter().map(design::in_sight)),
                )
        };
        // These are about saved work, so choosing one shows that part of the library.
        let saved = with_projects.then_some(Section::Saved);
        let sorts = [
            (ArtifactSort::Recent, "Recently updated"),
            (ArtifactSort::Name, "Name A–Z"),
            (ArtifactSort::Oldest, "Oldest first"),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, (sort, label))| {
            tab(
                ("artifact-sort", index),
                label,
                self.filter.sort == sort,
                cx,
            )
            .on_click(cx.listener(move |view, _, _, cx| {
                view.filter.sort = sort;
                view.page = 0;
                cx.notify();
            }))
        })
        .collect();
        let favorites = tab(
            "artifact-favorites",
            "Favorites",
            self.filter.favorites_only,
            cx,
        )
        .icon(IconName::Star)
        .on_click(cx.listener(move |view, _, _, cx| {
            let enabling = !view.filter.favorites_only;
            if enabling {
                view.projects.section = saved;
            }
            view.filter.favorites_only = enabling;
            view.page = 0;
            cx.notify();
        }));
        let mut folders = vec![
            tab(
                "artifact-folder-all",
                "All folders",
                self.filter.collection.is_none(),
                cx,
            )
            .on_click(cx.listener(|view, _, _, cx| {
                view.filter.collection = None;
                view.page = 0;
                cx.notify();
            })),
        ];
        folders.extend(
            collections
                .into_iter()
                .enumerate()
                .map(|(index, (folder, count))| {
                    let label = if folder.is_empty() {
                        "Unfiled"
                    } else {
                        &folder
                    };
                    tab(
                        ("artifact-folder", index),
                        format!("{label} ({count})"),
                        self.filter.collection.as_ref() == Some(&folder),
                        cx,
                    )
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.projects.section = saved;
                        view.filter.collection = Some(folder.clone());
                        view.page = 0;
                        cx.notify();
                    }))
                }),
        );
        let mut kinds = vec![
            tab(
                "artifact-kind-all",
                if with_projects {
                    "All types".to_owned()
                } else {
                    format!("All ({total})")
                },
                self.filter.kind.is_none(),
                cx,
            )
            .on_click(cx.listener(|view, _, _, cx| {
                view.filter.kind = None;
                view.page = 0;
                cx.notify();
            })),
        ];
        kinds.extend(kind_counts.into_iter().map(|(kind, count)| {
            let index = KINDS
                .iter()
                .position(|info| info.kind == kind)
                .unwrap_or_default();
            tab(
                ("artifact-kind", index),
                format!("{} ({count})", kind.info().plural),
                self.filter.kind == Some(kind),
                cx,
            )
            .icon(Icon::new(kind_icon(kind)))
            .on_click(cx.listener(move |view, _, _, cx| {
                view.projects.section = saved;
                view.filter.kind = Some(kind);
                view.page = 0;
                cx.notify();
            }))
        }));
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .child(group("Sort by", sorts))
            .child(group("Show only", vec![favorites]))
            .child(group("Folder", folders))
            .child(group("Type", kinds))
            .into_any_element()
    }

    /// Whether only some of the library is listed. **Saved work** is what is made here,
    /// and a filter that is taken off leaves the person there, so it does not count.
    pub(super) fn narrowed(&self, cx: &Context<Self>) -> bool {
        self.projects.scope.is_some()
            || self
                .projects
                .section
                .is_some_and(|section| section != Section::Saved)
            || self.has_file_filters()
            || !self.search.read(cx).value().trim().is_empty()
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
        self.past_notice(cx);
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

    pub(super) fn project_links(&self, a: &Artifact, cx: &Context<Self>) -> Option<AnyElement> {
        let shell = self.shell.upgrade()?;
        let state = &shell.read(cx).workspace().projects;
        let active = state.book.active();
        let t = design::tokens(cx);
        if active.is_empty() {
            return None;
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
                    view.past_notice(cx);
                    view.projects.clear_link();
                    view.projects.linking = open;
                    cx.notify();
                })),
            );
        }
        let mut body = v_flex().w_full().min_w_0().gap(t.space.compact).child(bar);
        if self.projects.linking && can_link {
            let mut list=v_flex().id("artifact-link-picker").test_support().w_full().min_w_0()
                .relative()
                .max_h(t.layout.composer_menu_max_height).overflow_y_scroll().gap(t.space.small)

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
                    let question = v_flex()
                        .relative()
                        .w_full()
                        .min_w_0()
                        .flex_shrink_0()
                        .gap(t.space.small)
                        .child(design::paragraph(explanation));
                    list = list.child(
                        question
                            .child(
                                h_flex()
                                    .w_full()
                                    .flex_wrap()
                                    .gap(t.space.small)
                                    .child(
                                        design::primary_button(
                                            "artifact-link-confirm",
                                            confirm,
                                            cx,
                                        )
                                        .disabled(sending)
                                        .accessibility_label(format!("{confirm} · {name}"))
                                        .on_click(
                                            cx.listener(|view, _, _, cx| view.submit_link(cx)),
                                        ),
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
                            )
                            .child(comes_into_sight(
                                ("artifact-link-question", index),
                                [&self.projects.links, &self.scroll],
                            )),
                    );
                }
            }
            body = body.child(
                div()
                    .relative()
                    .w_full()
                    .min_w_0()
                    .child(design::scrolls_before_its_page(&self.projects.links, list))
                    .child(comes_into_sight("artifact-link-list", [&self.scroll])),
            );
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
        Some(body.into_any_element())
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

/// The project a piece belongs to, and how many more.
pub(super) fn places(projects: &[&Project]) -> Option<String> {
    let first = projects.first()?;
    Some(if projects.len() == 1 {
        first.name.clone()
    } else {
        format!("{} +{}", first.name, projects.len() - 1)
    })
}

pub(super) fn card(
    entry: Entry<'_>,
    index: usize,
    read_as: &ReadAs,
    low: bool,
    cx: &Context<ArtifactsView>,
) -> AnyElement {
    if let Destination::Saved(a) = entry.destination {
        return artifact_card(a, &entry.projects, index, read_as, low, cx);
    }
    let Some(project) = entry.projects.first() else {
        return div().into_any_element();
    };
    let id = project.id.clone();
    let title = entry.title.into_owned();
    let look = match entry.destination {
        Destination::Saved(_) => unreachable!("saved work uses its original card"),
        Destination::Source(kind, source_index, path) => {
            let path = path.to_owned();
            let (icon, says, sign) = match kind {
                SourceKind::Note => (IconName::StickyNote, "Project note", "A note in a project"),
                SourceKind::Folder => (IconName::FolderOpen, "Folder", "A folder on this computer"),
                SourceKind::File => (IconName::FileText, "Document", "A file on this computer"),
            };
            Look {
                icon,
                sign,
                says: says.to_owned(),
                opens: format!("Open {title} in {}", project.name),
                open_id: "library-open",
                open: Box::new(cx.listener(move |view, _, _, cx| {
                    if let Some(shell) = view.shell.upgrade() {
                        shell.update(cx, |shell, cx| {
                            shell.open_project(&id, cx);
                            shell.read_project_source(&id, &path, cx);
                        });
                    }
                })),
                in_chat: project.sources.get(source_index).map(|src| {
                    crate::widgets::media_card::item_from_project_source(
                        &project.id,
                        project.revision,
                        source_index,
                        src,
                        project.updated_at.0,
                    )
                }),
            }
        }
        Destination::Meeting(meeting) => {
            let meeting = meeting.to_owned();
            Look {
                icon: IconName::Calendar,
                sign: "Notes from a meeting",
                says: "Meeting notes".into(),
                opens: format!("Open {title} in {}", project.name),
                open_id: "library-open",
                open: Box::new(cx.listener(move |view, _, window, cx| {
                    if let Some(shell) = view.shell.upgrade() {
                        shell.update(cx, |shell, cx| {
                            shell.open_artifact_meeting(&id, &meeting, window, cx);
                        });
                    }
                })),
                in_chat: None,
            }
        }
        Destination::Recording(recording) => {
            let name = recording.name.clone();
            Look {
                icon: match recording.source {
                    RecordingSource::Screen => IconName::Video,
                    RecordingSource::Microphone => IconName::Mic,
                    RecordingSource::System => IconName::Music,
                },
                sign: "Plays in your media player",
                says: format!("{} · On this computer", recording.size_label()),
                opens: format!("Play {title} from {}", project.name),
                open_id: "library-play",
                open: Box::new(cx.listener(move |view, _, _, cx| {
                    view.recording(
                        RecordingCommand::Open {
                            id: id.clone(),
                            name: name.clone(),
                        },
                        cx,
                    );
                })),
                in_chat: Some(crate::widgets::media_card::item_from_recording(
                    recording,
                    &LocalZone::utc(),
                )),
            }
        }
    };
    let project_id = project.id.clone();
    let mut quick = Vec::new();
    if let Some(item) = look.in_chat {
        quick.push(
            design::quiet_icon_button(
                ("library-show-in-chat", index),
                IconName::MessageSquare,
                "Show in chat",
                cx,
            )
            .accessibility_label(format!("Show {} in chat", item.title))
            .on_click(cx.listener(move |view, _, _, cx| {
                if let Some(shell) = view.shell.upgrade() {
                    shell.update(cx, |shell, cx| {
                        shell.present_media_in_chat(item.clone(), cx);
                    });
                }
            })),
        );
    }
    quick.push(
        design::quiet_icon_button(
            ("library-project-open", index),
            IconName::FolderOpen,
            "View project",
            cx,
        )
        .accessibility_label(format!("View project {}", project.name))
        .on_click(cx.listener(move |view, _, _, cx| view.go_to_project(&project_id, cx))),
    );
    let words = vec![
        tile::name(("library-item-title", index), &title, false, cx),
        tile::caption(
            ("library-item-meta", index),
            places(&entry.projects).map_or_else(
                || look.says.clone(),
                |place| format!("{} · {place}", look.says),
            ),
            cx,
        ),
    ];
    tile::tile(
        tile::Tile {
            ids: tile::TileIds {
                tile: ("library-item", index).into(),
                picture: ("library-item-picture", index).into(),
                open: (look.open_id, index).into(),
                words: ("library-item-words", index).into(),
            },
            picture: tile::Picture {
                glance: &Glance::Sign(look.sign),
                title: &title,
                icon: look.icon,
            },
            opens: look.opens,
            words,
            quick,
            low,
        },
        look.open,
        cx,
    )
    .test_support()
    .role(Role::Group)
    .aria_label(format!("{title} · {}", project.name))
    .into_any_element()
}

type Pressed = Box<dyn Fn(&ClickEvent, &mut Window, &mut gpui_kit::App)>;

/// How something that lives in a project is shown, and what opens it.
struct Look {
    icon: IconName,
    /// What its picture says, as there is no text of it to show here.
    sign: &'static str,
    says: String,
    opens: String,
    open_id: &'static str,
    open: Pressed,
    in_chat: Option<sovra_core::chat_media::ChatMediaItem>,
}
