//! Personal library. Project records stay in their original stores, so a
//! recording can never become a text export or acquire sharing permissions.
use super::{Artifact, ArtifactFilter, ArtifactLibrary, ArtifactSort};
use crate::{
    LocalZone, Timestamp,
    projects::{Project, ProjectsState, SavedRecording, SourceKind},
    text_search::{Needle, cmp_ignore_case},
};
use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap},
    path::Path,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Section {
    Saved,
    Recordings,
    Files,
    Notes,
    Meetings,
}

impl Section {
    pub fn label(self) -> &'static str {
        match self {
            Self::Saved => "Saved work",
            Self::Recordings => "Recordings",
            Self::Files => "Files",
            Self::Notes => "Notes",
            Self::Meetings => "Meetings",
        }
    }
}

impl SavedRecording {
    pub fn title(&self) -> String {
        self.title_in(&LocalZone::utc())
    }

    pub fn title_in(&self, zone: &LocalZone) -> String {
        let stamp = zone.rfc3339(self.recorded_at);
        let time = stamp.as_str();
        let short = time.get(..19).unwrap_or(time).replace('T', " · ");
        format!("{} · {short}", self.source.label())
    }

    pub fn size_label(&self) -> String {
        let kb = self.bytes.div_ceil(1000);
        if kb < 1000 {
            format!("{kb} KB")
        } else {
            format!("{}.{:01} MB", kb / 1000, kb % 1000 / 100)
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Destination<'a> {
    Saved(&'a Artifact),
    Recording(&'a SavedRecording),
    Source(SourceKind, usize, &'a Path),
    Meeting(&'a str),
}

#[derive(Debug)]
pub struct Entry<'a> {
    pub title: Cow<'a, str>,
    pub projects: Vec<&'a Project>,
    pub destination: Destination<'a>,
    created: Timestamp,
    pub(crate) updated: Timestamp,
}

impl Entry<'_> {
    pub fn section(&self) -> Section {
        match self.destination {
            Destination::Saved(_) => Section::Saved,
            Destination::Recording(_) => Section::Recordings,
            Destination::Source(SourceKind::Note, _, _) => Section::Notes,
            Destination::Source(_, _, _) => Section::Files,
            Destination::Meeting(_) => Section::Meetings,
        }
    }

    /// The moment the list is ordered by, for the heading it stands under.
    /// `None` when it is ordered by name.
    pub fn listed_at(&self, sort: ArtifactSort) -> Option<Timestamp> {
        match sort {
            ArtifactSort::Recent => Some(self.updated),
            ArtifactSort::Oldest => Some(self.created),
            ArtifactSort::Name => None,
        }
    }

    /// When it changed. A file or note of a project has no time of its own, only
    /// that of its project, so nothing is claimed about it.
    pub fn changed_at(&self) -> Option<Timestamp> {
        (!matches!(self.destination, Destination::Source(..))).then_some(self.updated)
    }
}

#[derive(Debug, Default)]
pub struct Results<'a> {
    pub items: Vec<Entry<'a>>,
    pub counts: BTreeMap<Section, usize>,
    pub total: usize,
}

impl ArtifactLibrary {
    /// Count the unfiltered library without sorting or formatting rows on every sidebar render.
    pub fn library_count(&self, state: &ProjectsState) -> usize {
        let project_items = state
            .book
            .all()
            .iter()
            .filter(|p| p.is_active())
            .map(|p| p.sources.iter().filter(|s| s.on).count() + p.meetings.len())
            .sum::<usize>();
        let recordings = state
            .recordings
            .iter()
            .filter(|r| {
                state
                    .book
                    .get(&r.project_id)
                    .is_some_and(Project::is_active)
            })
            .count();
        self.artifacts.len() + project_items + recordings
    }

    /// Associate a saved answer once, even if several projects refer to it.
    /// The returned rows borrow content and versions. Only the small visible
    /// page needs to be turned into controls by the caller.
    pub fn browse<'a>(
        &'a self,
        state: &'a ProjectsState,
        scope: Option<&str>,
        section: Option<Section>,
        filter: &ArtifactFilter,
        zone: &LocalZone,
    ) -> Results<'a> {
        Self::browse_items(
            &self.artifacts,
            &state.book,
            &state.recordings,
            scope,
            section,
            filter,
            zone,
        )
    }

    pub(crate) fn browse_items<'a>(
        artifacts: impl IntoIterator<Item = &'a Artifact>,
        book: &'a crate::projects::ProjectBook,
        recordings: &'a [SavedRecording],
        scope: Option<&str>,
        section: Option<Section>,
        filter: &ArtifactFilter,
        zone: &LocalZone,
    ) -> Results<'a> {
        let mut results = Results::default();
        let needle = Needle::new(&filter.query);
        let saved_only_filters =
            filter.favorites_only || filter.kind.is_some() || filter.collection.is_some();
        let need_saved_maps = section.is_none_or(|s| s == Section::Saved) || scope.is_some();
        let mut by_chat: HashMap<&str, &Project> = HashMap::new();
        let mut linked: HashMap<&str, Vec<&Project>> = HashMap::new();
        let mut active_projects: HashMap<&str, &Project> = HashMap::new();

        for project in book.active() {
            active_projects.insert(project.id.as_str(), project);
            if need_saved_maps {
                for id in &project.chats {
                    by_chat.insert(id.as_str(), project);
                }
                for id in &project.artifact_ids {
                    linked.entry(id.as_str()).or_default().push(project);
                }
            }
            let in_scope = scope.is_none_or(|id| project.id == id);
            for (index, source) in project.sources.iter().enumerate().filter(|(_, s)| s.on) {
                results.total += 1;
                if !in_scope {
                    continue;
                }
                let group = if source.kind == SourceKind::Note {
                    Section::Notes
                } else {
                    Section::Files
                };
                *results.counts.entry(group).or_default() += 1;
                if saved_only_filters || section.is_some_and(|s| s != group) {
                    continue;
                }
                let title = source.label();
                if needle.is_empty()
                    || needle.found_in(&title)
                    || needle.found_in(group.label())
                    || needle.found_in(&project.name)
                {
                    // Existing source rows don't record timestamps. Sort by their
                    // project's activity without claiming the file itself changed.
                    results.items.push(Entry {
                        title: Cow::Owned(title),
                        projects: vec![project],
                        destination: Destination::Source(source.kind, index, &source.path),
                        created: project.created_at,
                        updated: project.updated_at,
                    });
                }
            }
            for meeting in &project.meetings {
                results.total += 1;
                if !in_scope {
                    continue;
                }
                *results.counts.entry(Section::Meetings).or_default() += 1;
                if saved_only_filters || section.is_some_and(|s| s != Section::Meetings) {
                    continue;
                }
                if needle.is_empty()
                    || needle.found_in(&meeting.title)
                    || needle.found_in(Section::Meetings.label())
                    || needle.found_in(&project.name)
                    || needle.found_in(&meeting.notes)
                {
                    results.items.push(Entry {
                        title: Cow::Borrowed(&meeting.title),
                        projects: vec![project],
                        destination: Destination::Meeting(&meeting.id),
                        created: meeting.created_at,
                        updated: meeting.updated_at,
                    });
                }
            }
        }
        for recording in recordings {
            let Some(&project) = active_projects.get(recording.project_id.as_str()) else {
                continue;
            };
            results.total += 1;
            if scope.is_some_and(|id| project.id != id) {
                continue;
            }
            *results.counts.entry(Section::Recordings).or_default() += 1;
            if saved_only_filters || section.is_some_and(|s| s != Section::Recordings) {
                continue;
            }
            let title = recording.title_in(zone);
            if needle.is_empty()
                || needle.found_in(&title)
                || needle.found_in(Section::Recordings.label())
                || needle.found_in(&project.name)
                || needle.found_in(&recording.name)
            {
                results.items.push(Entry {
                    title: Cow::Owned(title),
                    projects: vec![project],
                    destination: Destination::Recording(recording),
                    created: recording.recorded_at,
                    updated: recording.recorded_at,
                });
            }
        }
        for a in artifacts {
            results.total += 1;
            if !need_saved_maps {
                // Its tab and the number on it stay while another one is chosen.
                *results.counts.entry(Section::Saved).or_default() += 1;
                continue;
            }
            let mut projects = linked.remove(a.id.as_str()).unwrap_or_default();
            if let Some(&origin) = by_chat.get(a.source.session_id.as_str()) {
                projects.retain(|p| p.id != origin.id);
                projects.insert(0, origin);
            }
            if scope.is_some_and(|id| !projects.iter().any(|p| p.id == id)) {
                continue;
            }
            *results.counts.entry(Section::Saved).or_default() += 1;
            if section.is_some_and(|s| s != Section::Saved)
                || (filter.favorites_only && !a.pinned)
                || filter.kind.is_some_and(|k| k != a.kind)
                || filter
                    .collection
                    .as_ref()
                    .is_some_and(|f| f != &a.collection)
            {
                continue;
            }
            if needle.is_empty()
                || needle.found_in(&a.title)
                || needle.found_in(Section::Saved.label())
                || projects.iter().any(|p| needle.found_in(&p.name))
                || needle.found_in(&a.collection)
                || needle.found_in(&a.source.author)
                || needle.found_in(&a.content)
            {
                results.items.push(Entry {
                    title: Cow::Borrowed(&a.title),
                    projects,
                    destination: Destination::Saved(a),
                    created: a.created_at,
                    updated: a.updated_at,
                });
            }
        }
        results.items.sort_by(|a, b| {
            let order = match filter.sort {
                ArtifactSort::Recent => b.updated.cmp(&a.updated),
                ArtifactSort::Oldest => a.created.cmp(&b.created),
                ArtifactSort::Name => cmp_ignore_case(&a.title, &b.title),
            };
            order.then_with(|| match (a.destination, b.destination) {
                (Destination::Saved(a), Destination::Saved(b)) => a.id.cmp(&b.id),
                _ => a.section().cmp(&b.section()),
            })
        });
        results
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        artifacts::{ArtifactDraft, ArtifactKind, ArtifactSource},
        projects::{ProjectSource, RecordingSource},
    };

    #[test]
    fn every_kind_is_counted_whichever_one_is_chosen() {
        let mut state = ProjectsState::default();
        let mut project = state.book.create("one", "Station", Timestamp(1)).unwrap();
        project.sources.push(ProjectSource {
            path: "Plan.pdf".into(),
            kind: SourceKind::File,
            on: true,
            shared: false,
        });
        state.book.put(project);
        let library = ArtifactLibrary {
            artifacts: vec![Artifact::from_draft(
                "id".into(),
                ArtifactDraft {
                    title: "Schedule".into(),
                    kind: ArtifactKind::Document,
                    language: String::new(),
                    content: "Monday".into(),
                    source: ArtifactSource::default(),
                },
                Timestamp(3),
            )],
            ..Default::default()
        };
        let counts = |section| {
            let filter = ArtifactFilter::default();
            library
                .browse(&state, None, section, &filter, &LocalZone::utc())
                .counts
        };
        let all = counts(None);
        assert_eq!(all.get(&Section::Saved), Some(&1));
        for section in [
            Section::Recordings,
            Section::Files,
            Section::Notes,
            Section::Meetings,
            Section::Saved,
        ] {
            assert_eq!(counts(Some(section)), all, "{section:?}");
        }
    }

    #[test]
    fn projects_reference_one_original_and_media_stays_local() {
        let mut state = ProjectsState::default();
        let mut first = state.book.create("one", "Station", Timestamp(1)).unwrap();
        first.chats.push("chat".into());
        first.sources.push(ProjectSource {
            path: "Plan.pdf".into(),
            kind: SourceKind::File,
            on: true,
            shared: false,
        });
        first.sources.push(ProjectSource {
            path: "Private.txt".into(),
            kind: SourceKind::Note,
            on: false,
            shared: false,
        });
        state.book.put(first);
        let mut second = state.book.create("two", "Orchard", Timestamp(2)).unwrap();
        second.artifact_ids.push("id".into());
        state.book.put(second.clone());
        state.recordings.push(SavedRecording {
            project_id: "two".into(),
            name: "sample.mkv".into(),
            source: RecordingSource::Screen,
            recorded_at: Timestamp(4000),
            bytes: 2_400_000,
        });
        let library = ArtifactLibrary {
            artifacts: vec![Artifact::from_draft(
                "id".into(),
                ArtifactDraft {
                    title: "Schedule".into(),
                    kind: ArtifactKind::Document,
                    language: String::new(),
                    content: "Monday".into(),
                    source: ArtifactSource {
                        session_id: "chat".into(),
                        ..Default::default()
                    },
                },
                Timestamp(3),
            )],
            ..Default::default()
        };
        let browse = |scope, section, query: &str| {
            library.browse(
                &state,
                scope,
                section,
                &ArtifactFilter {
                    query: query.into(),
                    ..Default::default()
                },
                &LocalZone::utc(),
            )
        };
        {
            let result = browse(None, None, "");
            assert_eq!(result.items.len(), 3);
            assert_eq!(library.library_count(&state), result.items.len());
            assert_eq!(result.items[0].section(), Section::Recordings);
            assert_eq!(result.items[1].projects.len(), 2);
            assert_eq!(result.items[2].title, "Plan.pdf");
            assert_eq!(
                state.recordings[0].title(),
                "Screen · 1970-01-01 · 00:00:04"
            );
            assert_eq!(state.recordings[0].size_label(), "2.4 MB");
            assert_eq!(browse(Some("two"), None, "").items.len(), 2);
            assert_eq!(browse(None, Some(Section::Saved), "Orchard").items.len(), 1);
            assert_eq!(browse(None, Some(Section::Files), "Monday").items.len(), 0);
            assert_eq!(browse(None, None, "private").items.len(), 0);
        }
        second.deleted_at = Some(Timestamp(6));
        state.book.put(second);
        let filtered = library.browse(
            &state,
            None,
            None,
            &ArtifactFilter::default(),
            &LocalZone::utc(),
        );
        assert_eq!(filtered.items.len(), 2);
        assert_eq!(filtered.items[0].projects.len(), 1);
        assert_eq!(library.library_count(&state), filtered.items.len());
    }
}
