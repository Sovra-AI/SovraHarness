//! A scoped list of the project's existing items. Only the selected reader
//! fetches document text. A recording stays in its local media folder.
use super::*;
use sovra_core::artifacts::{
    ArtifactFilter,
    library::{Destination, Entry, Section},
};
use sovra_core::projects::RecordingCommand;

const PAGE: usize = 24;

const FILTERS: [(Option<Section>, &str); 6] = [
    (None, "project-filter-all"),
    (Some(Section::Recordings), "project-filter-recordings"),
    (Some(Section::Files), "project-filter-files"),
    (Some(Section::Notes), "project-filter-notes"),
    (Some(Section::Meetings), "project-filter-meetings"),
    (Some(Section::Saved), "project-filter-saved"),
];

pub(super) struct Library {
    project: Option<String>,
    query: Entity<InputState>,
    filter: Option<Section>,
    limit: usize,
    reset: bool,
    _subscription: Subscription,
}

impl Library {
    pub(super) fn new(window: &mut Window, cx: &mut Context<ProjectsView>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Find a project artifact"));
        let subscription = cx.subscribe_in(&query, window, |view, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                view.library.limit = PAGE;
                cx.notify();
            }
        });
        Self {
            project: None,
            query,
            filter: None,
            limit: PAGE,
            reset: false,
            _subscription: subscription,
        }
    }

    pub(super) fn scope(
        &mut self,
        project: Option<&str>,
        window: &mut Window,
        cx: &mut Context<ProjectsView>,
    ) {
        if self.project.as_deref() != project {
            self.project = project.map(str::to_owned);
            self.filter = None;
            self.reset = true;
        }
        if std::mem::take(&mut self.reset) {
            self.limit = PAGE;
            self.query
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
    }
}

enum Target {
    Recording(String),
    Source(PathBuf),
    Meeting(String),
    Saved(String, ArtifactKind),
}

struct Row {
    title: String,
    detail: String,
    icon: IconName,
    target: Target,
    chat_item: Option<sovra_core::chat_media::ChatMediaItem>,
}

impl Row {
    fn from_entry(entry: Entry<'_>, project: &Project, zone: &sovra_core::LocalZone) -> Self {
        let title = entry.title.into_owned();
        match entry.destination {
            Destination::Recording(clip) => Self::recording(clip, title),
            Destination::Saved(artifact) => {
                let mut row = Self::saved(
                    &artifact.id,
                    title,
                    artifact.kind,
                    &artifact.source.session_id,
                    project,
                );
                row.chat_item = Some(crate::widgets::media_card::item_from_artifact(artifact));
                row
            }
            Destination::Meeting(id) => {
                let detail = project.meeting(id).map_or_else(
                    || "Meeting".to_owned(),
                    |meeting| format!("Meeting · {}", meetings::date(zone, meeting.updated_at)),
                );
                Self {
                    title,
                    detail,
                    icon: IconName::Calendar,
                    target: Target::Meeting(id.to_owned()),
                    chat_item: None,
                }
            }
            Destination::Source(kind, source_index, path) => {
                let detail = match kind {
                    SourceKind::Note => "Note",
                    SourceKind::File => "File",
                    SourceKind::Folder => "Folder",
                };
                let chat_item = project.sources.get(source_index).map(|src| {
                    crate::widgets::media_card::item_from_project_source(
                        &project.id,
                        project.revision,
                        source_index,
                        src,
                        project.updated_at.0,
                    )
                });
                Self {
                    title,
                    detail: detail.to_owned(),
                    icon: source_icon(kind),
                    target: Target::Source(path.to_owned()),
                    chat_item,
                }
            }
        }
    }

    fn recording(clip: &SavedRecording, title: String) -> Self {
        let icon = match clip.source {
            RecordingSource::Screen => IconName::Video,
            RecordingSource::Microphone => IconName::Mic,
            RecordingSource::System => IconName::Music,
        };
        Self {
            title,
            detail: format!("{} · On this computer", clip.size_label()),
            icon,
            target: Target::Recording(clip.name.clone()),
            chat_item: Some(crate::widgets::media_card::item_from_recording(
                clip,
                &sovra_core::LocalZone::utc(),
            )),
        }
    }

    fn saved(
        id: &str,
        title: String,
        kind: ArtifactKind,
        session: &str,
        project: &Project,
    ) -> Self {
        let origin = if project.chats.iter().any(|chat| chat == session) {
            "Project chat"
        } else {
            "Linked"
        };
        Self {
            title: title.clone(),
            detail: format!("{} · {origin}", kind.label()),
            icon: crate::artifacts_view::kind_icon(kind),
            target: Target::Saved(id.into(), kind),
            chat_item: Some(sovra_core::chat_media::ChatMediaItem::from_artifact_saved(
                id.to_owned(),
                title,
                kind,
            )),
        }
    }

    fn render(self, index: usize, project: &Project, cx: &mut Context<ProjectsView>) -> AnyElement {
        let t = design::tokens(cx);
        let id = project.id.clone();
        let (key, action) = match &self.target {
            Target::Recording(_) => ("project-library-recording", "Play on this computer"),
            Target::Meeting(_) => ("project-library-meeting", "Open meeting"),
            Target::Saved(..) => ("project-artifact", "Open"),
            Target::Source(_) => ("project-library-source", "Open"),
        };
        let label = format!("{action} {} · {}", self.title, self.detail);
        let chat_button = self.chat_item.map(|item| {
            let show_label = format!("Show {} in chat", self.title);
            let show_key = format!("{key}-show-in-chat");
            design::button((SharedString::from(show_key), index), "", cx)
                .ghost()
                .xsmall()
                .icon(Icon::new(IconName::MessageSquare))
                .accessibility_label(show_label)
                .tooltip("Show in chat")
                .on_click(cx.listener(move |view, _, _, cx| {
                    if let Some(shell) = view.shell.upgrade() {
                        shell.update(cx, |shell, cx| {
                            shell.present_media_in_chat(item.clone(), cx);
                        });
                    }
                }))
        });
        let main = design::button((key, index), "", cx)
            .ghost()
            .flex_1()
            .min_w_0()
            .h_auto()
            .justify_start()
            .p(t.space.small)
            .accessibility_label(label.clone())
            .tooltip(label)
            .child(
                Icon::new(self.icon)
                    .small()
                    .flex_shrink_0()
                    .text_color(t.text_secondary),
            )
            .child(
                v_flex()
                    .min_w_0()
                    .flex_1()
                    .gap(t.space.hair)
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .truncate()
                            .text_left()
                            .sovra_text(TextRole::Body, cx)
                            .child(self.title),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .truncate()
                            .text_left()
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(t.text_secondary)
                            .child(self.detail),
                    ),
            )
            .on_click(cx.listener(move |view, _, window, cx| {
                let Some(shell) = view.shell.upgrade() else {
                    return;
                };
                let Some(project) = shell
                    .read(cx)
                    .state
                    .projects
                    .opened()
                    .filter(|p| p.id == id && p.is_active())
                else {
                    return;
                };
                match &self.target {
                    Target::Recording(name) => recording::local(
                        RecordingCommand::Open {
                            id: id.clone(),
                            name: name.clone(),
                        },
                        cx,
                    ),
                    Target::Source(path) => {
                        if project.sources.iter().any(|s| &s.path == path && s.on) {
                            let scope = project.file_scope();
                            view.read_source(&id, scope, path, cx);
                        } else {
                            view.sources_now(cx);
                            view.say(
                                "This item is off. Switch it on in Context to read it here.".into(),
                                cx,
                            );
                        }
                    }
                    Target::Meeting(meeting) => view.open_library_meeting(&id, meeting, window, cx),
                    Target::Saved(key, kind) => {
                        if !shell
                            .read(cx)
                            .state
                            .artifacts
                            .get(key)
                            .is_some_and(|a| project.includes_artifact(a))
                        {
                            return;
                        }
                        if kind.previews_as_source() || *kind == ArtifactKind::Screen {
                            shell.update(cx, |shell, cx| shell.open_artifact(key, cx));
                        } else {
                            view.read_project_artifact(&id, key, cx);
                        }
                    }
                }
            }));
        h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap(t.space.hair)
            .child(main)
            .children(chat_button)
            .into_any_element()
    }
}

impl ProjectsView {
    pub(crate) fn artifacts_now(&mut self, id: &str, cx: &mut Context<Self>) {
        self.seen = Some(id.to_owned());
        self.library.project = Some(id.to_owned());
        self.library.reset = true;
        self.library.filter = None;
        self.panel = Panel::Saved;
        self.more = false;
        self.focus = PageFocus::Wanted;
        self.scroll.set_offset(gpui_kit::Point::default());
        cx.notify();
    }

    pub(crate) fn recordings_now(&mut self, id: &str, cx: &mut Context<Self>) {
        self.artifacts_now(id, cx);
        self.library.filter = Some(Section::Recordings);
    }

    pub(crate) fn open_library_meeting(
        &mut self,
        id: &str,
        meeting: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = id.to_owned();
        let meeting = meeting.to_owned();
        self.meetings_now(&id, cx);
        cx.defer_in(window, move |view, window, cx| {
            if view.panel != Panel::Meetings || view.open_id(cx).as_ref() != Some(&id) {
                return;
            }
            if view.meetings.editing(&id) {
                view.say(
                    "Finish or cancel the open meeting draft first. Your notes are still here."
                        .into(),
                    cx,
                );
            } else {
                view.focus = PageFocus::Kept;
                view.edit_meeting(&id, Some(&meeting), window, cx);
            }
        });
    }

    pub(super) fn recent_artifacts(
        &self,
        shown: &Shown,
        project: &Project,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let id = project.id.clone();
        let zone = self
            .shell
            .upgrade()
            .map_or_else(sovra_core::LocalZone::utc, |s| {
                s.read(cx).state.local_zone_or_utc()
            });
        v_flex()
            .id("project-saved")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .justify_between()
                    .child(section_title("project-saved-title", "Artifacts", cx))
                    .child(
                        design::button("project-show-artifacts", "View all", cx)
                            .small()
                            .ghost()
                            .accessibility_label("View all project artifacts")
                            .on_click(
                                cx.listener(move |view, _, _, cx| view.artifacts_now(&id, cx)),
                            ),
                    ),
            )
            .children(
                shown
                    .last_recording
                    .as_ref()
                    .map(|clip| Row::recording(clip, clip.title_in(&zone)).render(0, project, cx)),
            )
            .children(shown.saved.iter().take(3).enumerate().map(|(index, a)| {
                Row::saved(&a.id, a.title.clone(), a.kind, &a.session_id, project)
                    .render(index, project, cx)
            }))
            .into_any_element()
    }

    pub(super) fn library_panel(
        &self,
        shown: &Shown,
        project: &Project,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let filter = self.library.filter;
        let query = self.library.query.read(cx).value().trim().to_lowercase();
        let id = project.id.clone();
        let mut list = v_flex()
            .id("project-saved")
            .test_support()
            .min_w_0()
            .w_full()
            .gap(t.space.small)
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .justify_between()
                    .gap(t.space.compact)
                    .child(section_title("project-saved-title", "Artifacts", cx))
                    .child(
                        design::button("project-build-view", "Build a view", cx)
                            .small()
                            .ghost()
                            .icon(IconName::LayoutDashboard)
                            .tooltip("Describe a screen to build in project chat")
                            .on_click(cx.listener(|view, _, window, cx| {
                                let _ = view
                                    .shell
                                    .update(cx, |shell, cx| shell.build_project_view(window, cx));
                            })),
                    ),
            )
            .child(
                Input::new(&self.library.query)
                    .id("project-artifact-search")
                    .aria_label("Search project artifacts"),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.hair)
                    .children(FILTERS.into_iter().map(|(key, control)| {
                        let label = key.map_or("All", Section::label);
                        design::button(control, label, cx)
                            .small()
                            .ghost()
                            .selected(filter == key)
                            .toggled(filter == key)
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.library.filter = key;
                                view.library.limit = PAGE;
                                cx.notify();
                            }))
                    })),
            );
        if matches!(filter, Some(Section::Recordings) | None) {
            if !shown.recordings_loaded {
                list = list.child(caption(
                    "project-recording-loading",
                    "Looking for recordings…",
                    cx,
                ));
            }
            if let Some(message) = &shown.recording_notice {
                list = list.child(caption("project-recording-notice", message.clone(), cx));
            }
            if shown.recording_notice.is_some() || filter == Some(Section::Recordings) {
                list = list.child(
                    h_flex()
                        .w_full()
                        .flex_wrap()
                        .gap(t.space.small)
                        .child(
                            design::button("project-refresh-recordings", "Refresh", cx)
                                .small()
                                .ghost()
                                .icon(IconName::RefreshCw)
                                .accessibility_label("Refresh recordings")
                                .on_click(|_, _, cx| {
                                    recording::local(RecordingCommand::Refresh, cx);
                                }),
                        )
                        .child(
                            design::button("project-recordings-folder", "Open folder", cx)
                                .small()
                                .ghost()
                                .icon(IconName::Folder)
                                .accessibility_label("Open recordings folder")
                                .on_click(move |_, _, cx| {
                                    recording::local(
                                        RecordingCommand::OpenFolder { id: id.clone() },
                                        cx,
                                    );
                                }),
                        ),
                );
            }
        }
        let Some(shell) = self.shell.upgrade() else {
            return list.into_any_element();
        };
        let state = &shell.read(cx).state;
        let zone = state.local_zone_or_utc();
        let results = state.artifacts.browse(
            &state.projects,
            Some(&project.id),
            filter,
            &ArtifactFilter {
                query: query.clone(),
                ..Default::default()
            },
            &zone,
        );
        let total = results.items.len();
        let rows = results
            .items
            .into_iter()
            .take(self.library.limit)
            .map(|entry| Row::from_entry(entry, project, &zone))
            .collect::<Vec<_>>();
        let mut counters = BTreeMap::<&str, usize>::new();
        for row in rows {
            let key = match &row.target {
                Target::Recording(_) => "recording",
                Target::Meeting(_) => "meeting",
                Target::Saved(..) => "saved",
                Target::Source(_) => "source",
            };
            let index = counters.entry(key).or_default();
            list = list.child(row.render(*index, project, cx));
            *index += 1;
        }
        if total == 0 {
            if !query.is_empty() {
                list = list
                    .child(caption(
                        "project-no-match",
                        "No matches in this selection.",
                        cx,
                    ))
                    .child(
                        design::button("project-artifact-clear", "Clear search and filters", cx)
                            .small()
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.library.reset = true;
                                view.library.filter = None;
                                cx.notify();
                            })),
                    );
            } else if filter != Some(Section::Recordings)
                || shown.recordings_loaded && shown.recording_notice.is_none()
            {
                let help = match filter {
                    None => {
                        "Use Add for a file or note, Record for audio or video, or Save under a reply."
                    }
                    Some(Section::Recordings) => {
                        "Choose Record to capture your screen or audio. Recordings stay on this computer."
                    }
                    Some(Section::Files) => "Choose Add to bring in a file or folder.",
                    Some(Section::Notes) => {
                        "Type “Add note” followed by your note in project chat."
                    }
                    Some(Section::Meetings) => {
                        "Open Meetings and choose New meeting to keep notes here."
                    }
                    Some(Section::Saved) => {
                        "Use Save under a reply or link existing work from the Artifacts page."
                    }
                };
                list = list.child(caption("project-no-saved", help, cx));
            }
        } else if total > self.library.limit {
            list = list.child(
                design::button(
                    "project-library-more",
                    format!("Show more ({} left)", total - self.library.limit),
                    cx,
                )
                .small()
                .on_click(cx.listener(|view, _, _, cx| {
                    view.library.limit += PAGE;
                    cx.notify();
                })),
            );
        }
        list.into_any_element()
    }
}
