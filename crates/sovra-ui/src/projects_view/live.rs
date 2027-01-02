//! Where an open project is shared live, and what was saved here and not shared yet.
use sovra_core::group::{GroupSummary, Space};
use sovra_core::projects::SharedPlace;

use super::*;

/// One place, or an older copy whose group is not known.
struct LiveLine {
    words: String,
    /// Something is not sent.
    failed: bool,
    /// The person can try again.
    retry: bool,
    place: Option<SharedPlace>,
}

/// "Family", "Anna in Family" or "Builders in Family".
fn place_name(place: &SharedPlace, groups: &[GroupSummary]) -> String {
    let Some(group) = groups.iter().find(|group| group.group == place.group) else {
        return "your group".to_owned();
    };
    let inside = match place.space {
        Space::Group => None,
        Space::Department { id } => (group.circles.iter())
            .find(|(circle, _)| *circle == id)
            .map(|(_, name)| name.as_str()),
        Space::Pair { people } => (group.others.iter())
            .find(|(person, _)| people.contains(person))
            .map(|(_, name)| name.as_str()),
    };
    match inside {
        Some(name) => format!("{name} in {}", group.name),
        None if place.space == Space::Group => group.name.clone(),
        // Never the group's name alone: that would say everyone in it gets this.
        None => format!("some people in {}", group.name),
    }
}

fn live_lines(project: &Project, groups: &[GroupSummary], at_home: bool) -> Vec<LiveLine> {
    if project.unplaced_uid().is_some() {
        return (!project.unplaced.is_empty())
            .then(|| LiveLine {
                words: "Saved here, not shared. Sovra can't tell which group this copy came \
                        from, so nothing was sent. You can add the project again in Groups."
                    .to_owned(),
                failed: true,
                retry: true,
                place: None,
            })
            .into_iter()
            .collect();
    }
    (project.shared_places.iter())
        .filter_map(|place| {
            let name = place_name(place, groups);
            let refused = project.cannot_take(place.group);
            let words = match (refused, place.not_shared()) {
                (Some(why), _) => {
                    format!("Not shared with {name} any more. {}", why.reason(None))
                }
                (None, Some(why)) => format!("Saved here, not shared yet with {name}. {why}"),
                (None, None) if at_home => {
                    let others = if project.holds_back_from(&place.space) {
                        " What others wrote for other people is not."
                    } else {
                        ""
                    };
                    format!(
                        "Shared live with {name}. What you change here is sent there, too.{others}"
                    )
                }
                (None, None) => return None,
            };
            let failed = refused.is_some() || place.not_shared().is_some();
            Some(LiveLine {
                words,
                failed,
                retry: failed && refused.is_none(),
                place: Some(place.clone()),
            })
        })
        .collect()
}

impl ProjectsView {
    /// What went wrong is on every page of the project, since the change was made on
    /// one of them. That all is well is only on the first one.
    pub(super) fn live_part(
        &self,
        project: &Project,
        groups: &[GroupSummary],
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        live_lines(project, groups, self.panel == Panel::Closed)
            .into_iter()
            .enumerate()
            .map(|(index, line)| Self::live_line(index, line, &project.id, cx))
            .collect()
    }

    fn live_line(
        index: usize,
        line: LiveLine,
        project: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let key = PendingDelete::project_thing(
            project,
            std::path::Path::new(&format!("live-place-{index}")),
        );
        let armed = PendingDelete::is(cx, &key);
        let (id, place) = (project.to_owned(), line.place);
        let words = div()
            .id(("project-live-text", index))
            .test_support()
            .role(if line.failed { Role::Alert } else { Role::Note })
            .aria_label(line.words.clone())
            .prefer_width(t.layout.card_min_width)
            .sovra_text(TextRole::Detail, cx)
            .child(design::paragraph(line.words));
        h_flex()
            .id(("project-live", index))
            .test_support()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.small)
            .p(t.space.small)
            .rounded(t.radius.card)
            .bg(if line.failed {
                t.board.failed_soft
            } else {
                t.board.accent_soft
            })
            .child(if line.failed {
                design::announced(words)
            } else {
                words
            })
            .when(line.retry, |row| {
                row.child(design::in_sight(
                    design::calm_button(("project-live-retry", index), "Try again", cx).on_click(
                        cx.listener(|_, _, _, cx| {
                            send(ProjectCommand::ShareWaiting, cx);
                            cx.notify();
                        }),
                    ),
                ))
            })
            .child(design::in_sight(
                design::text_button(
                    ("project-live-stop", index),
                    if armed {
                        "Stop sharing?"
                    } else {
                        "Stop sharing"
                    },
                    cx,
                )
                .tooltip("Your later changes stay here. What was shared already stays there.")
                .on_click(cx.listener(move |view, _, _, cx| {
                    let sure = (view.shell)
                        .update(cx, |shell, cx| shell.confirm_delete(key.clone(), cx))
                        .unwrap_or(false);
                    if sure {
                        let (id, place) = (id.clone(), place.clone().map(Box::new));
                        send(ProjectCommand::StopSharing { id, place }, cx);
                    }
                    cx.notify();
                })),
            ))
            .into_any_element()
    }
}
