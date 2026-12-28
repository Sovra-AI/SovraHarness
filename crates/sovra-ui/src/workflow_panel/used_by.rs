//! Which workflows use each connected app, for the card of that app on the Connections
//! page and for the warning before it is paused or removed.
//!
//! It is read from the workflows themselves as they are saved, so it is never a list of
//! its own that could be wrong. A workflow is read again only when it was saved since.

use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

use gpui_kit::Context;
use sovra_core::artifacts::{Artifact, ArtifactEvent, ArtifactKind, ArtifactLibrary};
use sovra_core::workflow_desk::WorkflowRow;
use sovra_core::workflows::{ActionName, Definition, WorkflowId, connected_name, connected_tool};
use sovra_core::{Event, Timestamp};

use super::parts::shown;
use crate::shell::Shell;

/// One workflow that uses an app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UsedBy {
    pub(crate) workflow: WorkflowId,
    /// As the list of workflows calls it.
    pub(crate) title: String,
    pub(crate) on: bool,
    /// Only a kept version uses it, and that can be the one in use: what the workflow is
    /// now does not.
    pub(crate) kept_only: bool,
}

/// The workflows that use each service, by the service's id, in the order of the list.
pub(crate) type Uses = HashMap<String, Vec<UsedBy>>;

/// The services one saved workflow uses, and when it was saved.
struct Read {
    saved: Timestamp,
    now: BTreeSet<String>,
    kept: BTreeSet<String>,
}

/// What the window knows of who uses what.
#[derive(Default)]
pub(crate) struct AppUses {
    read: HashMap<String, Read>,
    uses: Rc<Uses>,
}

/// The services the workflow saved as `text` uses.
fn services_in(text: &str) -> BTreeSet<String> {
    // Most workflows use none. Those are not read at all.
    let marker = connected_name("", "");
    let begins = marker.as_str().strip_suffix('.').unwrap_or_default();
    if !text.contains(begins) {
        return BTreeSet::new();
    }
    let Ok(definition) = Definition::from_json(text) else {
        return BTreeSet::new();
    };
    definition
        .actions()
        .into_iter()
        .filter_map(|action: &ActionName| connected_tool(action))
        .map(|(service, _)| service.to_owned())
        .collect()
}

impl Read {
    fn of(artifact: &Artifact) -> Self {
        Self {
            saved: artifact.updated_at,
            now: services_in(&artifact.content),
            kept: artifact
                .versions
                .iter()
                .flat_map(|version| services_in(&version.content))
                .collect(),
        }
    }
}

impl AppUses {
    /// Reads what changed since the last time. `None` when who uses what is the same.
    fn follow(&mut self, library: &ArtifactLibrary, rows: &[WorkflowRow]) -> Option<Rc<Uses>> {
        let saved: HashMap<&str, &Artifact> = library
            .artifacts
            .iter()
            .filter(|artifact| artifact.kind == ArtifactKind::Workflow)
            .map(|artifact| (artifact.id.as_str(), artifact))
            .collect();
        self.read.retain(|id, _| saved.contains_key(id.as_str()));
        let mut uses = Uses::new();
        for row in rows {
            let Some(artifact) = saved.get(row.id.as_str()) else {
                continue;
            };
            let read = self
                .read
                .entry(artifact.id.clone())
                .and_modify(|read| {
                    if read.saved != artifact.updated_at {
                        *read = Read::of(artifact);
                    }
                })
                .or_insert_with(|| Read::of(artifact));
            // Which kept version is in use is the desk's to know. While the workflow is on
            // and changed since, any of them may be.
            let maybe = read
                .kept
                .difference(&read.now)
                .filter(|_| row.on && row.changes_not_in_use)
                .map(|service| (service, true));
            for (service, kept_only) in read.now.iter().map(|one| (one, false)).chain(maybe) {
                uses.entry(service.clone()).or_default().push(UsedBy {
                    workflow: row.id.clone(),
                    title: shown(row.shown_as.clone()).to_string(),
                    on: row.on,
                    kept_only,
                });
            }
        }
        if uses == *self.uses {
            return None;
        }
        self.uses = Rc::new(uses);
        Some(self.uses.clone())
    }
}

impl Shell {
    /// Who uses which app, once `event` is in the window's state. Only what can change it
    /// is looked at.
    pub(crate) fn app_uses_follow(&mut self, event: &Event, cx: &mut Context<Self>) {
        let news = matches!(
            event,
            Event::WorkflowDesk(_)
                | Event::Artifacts(
                    ArtifactEvent::Loaded(_)
                        | ArtifactEvent::Saved(_)
                        | ArtifactEvent::Deleted { .. },
                )
        );
        if !news {
            return;
        }
        let state = &self.state;
        let Some(uses) = self
            .app_uses
            .follow(&state.artifacts, &state.workflow_desk.workflows)
        else {
            return;
        };
        self.models.update(cx, |models, cx| {
            models.services_screen.uses = uses;
            cx.notify();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sovra_core::artifacts::{ArtifactDraft, ArtifactSource};
    use sovra_core::workflows::Limits;

    fn saved(id: &str, actions: &[ActionName], at: i64) -> Artifact {
        let steps: Vec<serde_json::Value> = actions
            .iter()
            .enumerate()
            .map(|(at, action)| {
                serde_json::json!({ "do": { "id": format!("step{at}"), "action": action } })
            })
            .collect();
        let text = serde_json::json!({
            "schema_version": 1, "id": id, "title": "Morning summary", "when": "by_hand",
            "steps": steps, "limits": Limits::starter(),
        })
        .to_string();
        assert!(Definition::from_json(&text).is_ok(), "{text}");
        Artifact::from_draft(
            id.to_owned(),
            ArtifactDraft {
                kind: ArtifactKind::Workflow,
                title: "Morning summary".to_owned(),
                content: text,
                language: "json".to_owned(),
                source: ArtifactSource::default(),
            },
            Timestamp(at),
        )
    }

    fn row(id: &str, on: bool, changes_not_in_use: bool) -> WorkflowRow {
        WorkflowRow {
            id: WorkflowId::new(id),
            title: "Morning summary".to_owned(),
            shown_as: "Morning summary".to_owned(),
            on,
            steps: Some(1),
            changes_not_in_use,
            proposal_waiting: false,
            next: None,
            created_at: Timestamp(0),
            updated_at: Timestamp(0),
            problem: None,
            hash: None,
            when: None,
            put_to_use: false,
            glance: Vec::new(),
            waits_to_go_live: false,
        }
    }

    fn library(artifacts: Vec<Artifact>) -> ArtifactLibrary {
        ArtifactLibrary {
            artifacts,
            ..ArtifactLibrary::default()
        }
    }

    #[test]
    fn who_uses_an_app_is_read_from_the_workflows_and_only_told_when_it_changes() {
        let notion = connected_name("notion", "search");
        let own = ActionName::new("write_a_line");
        let mut uses = AppUses::default();
        let rows = [row("a", true, false), row("b", false, false)];
        let first = library(vec![
            saved("a", &[own.clone(), notion.clone()], 1),
            saved("b", std::slice::from_ref(&own), 1),
        ]);
        let found = uses.follow(&first, &rows).expect("one uses it");
        let by: Vec<(&str, bool, bool)> = found["notion"]
            .iter()
            .map(|one| (one.workflow.as_str(), one.on, one.kept_only))
            .collect();
        assert_eq!(by, [("a", true, false)]);
        assert_eq!(uses.follow(&first, &rows), None, "nothing is new");

        // The other one uses it too now, and the first does not any more.
        let next = library(vec![saved("a", &[own], 2), saved("b", &[notion], 2)]);
        let found = uses.follow(&next, &rows).expect("another uses it");
        assert_eq!(found["notion"].len(), 1);
        assert_eq!(found["notion"][0].workflow.as_str(), "b");
    }

    #[test]
    fn a_version_that_may_still_be_in_use_counts() {
        let notion = connected_name("notion", "search");
        let mut one = saved("a", &[notion], 1);
        let without = saved("a", &[], 2);
        one.edit("Morning summary", &without.content, Timestamp(2));
        assert_eq!(one.versions.len(), 1, "what it was is kept");
        let library = library(vec![one]);
        let found = AppUses::default().follow(&library, &[row("a", true, true)]);
        let found = found.expect("the version in use may use it");
        assert!(found["notion"][0].kept_only);
        // Nothing of it is in use, or all of it is what the workflow is now.
        for row in [row("a", false, false), row("a", true, false)] {
            assert_eq!(AppUses::default().follow(&library, &[row]), None);
        }
    }
}
