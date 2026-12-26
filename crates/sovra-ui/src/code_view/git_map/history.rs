//! A small native history graph. Each row owns its segment of the lines, so
//! they stay aligned when a subject wraps or a commit is opened for inspection.
use super::*;
use gpui_kit::{Bounds, PathBuilder, canvas, fill, point, size};
use sovra_core::code::git_map::Commit;

#[derive(Debug, Default)]
struct Segment {
    lane: usize,
    through: Vec<usize>,
    parents: Vec<usize>,
}

/// Assign lanes to pending parents in Git's topological order. Stop the line
/// at the last known commit rather than implying a link beyond the snapshot.
fn graph(commits: &[Commit]) -> (usize, Vec<Segment>) {
    let mut pending = Vec::<Option<&str>>::new();
    let mut rows = Vec::with_capacity(commits.len());
    for (i, commit) in commits.iter().enumerate() {
        let lane = pending
            .iter()
            .position(|id| *id == Some(&commit.id))
            .unwrap_or(0);
        if let Some(slot) = pending.get_mut(lane) {
            *slot = None;
        }
        let mut segment = Segment {
            lane,
            through: pending
                .iter()
                .enumerate()
                .filter_map(|(at, id)| id.is_some().then_some(at))
                .collect(),
            parents: Vec::new(),
        };
        for parent in &commit.parents {
            if !commits[i + 1..].iter().any(|entry| entry.id == *parent) {
                continue;
            }
            let at = if let Some(at) = pending.iter().position(|id| *id == Some(parent)) {
                at
            } else if segment.parents.is_empty() && lane < pending.len() {
                pending[lane] = Some(parent);
                lane
            } else if let Some(at) = pending.iter().position(Option::is_none) {
                pending[at] = Some(parent);
                at
            } else {
                pending.push(Some(parent));
                pending.len() - 1
            };
            segment.parents.push(at);
        }
        rows.push(segment);
    }
    (pending.len().max(1), rows)
}

impl Segment {
    fn draw(self, lanes: usize, first: bool, selected: bool, cx: &App) -> AnyElement {
        let t = design::tokens(cx);
        // A rare wide merge still lists every parent in text. Do not fold
        // distinct paths onto the same line or squeeze the commit titles.
        if lanes > 4 {
            return Icon::new(if self.parents.len() > 1 {
                IconName::GitMerge
            } else {
                IconName::GitCommitHorizontal
            })
            .small()
            .mt(t.space.small)
            .into_any_element();
        }
        let pitch = t.layout.badge_size;
        let width = pitch * f32::from(u8::try_from(lanes).unwrap_or(1));
        let track = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let rem = window.rem_size();
                let ink =
                    |lane: usize| t.tiles.categories[lane % t.tiles.categories.len()].foreground;
                let step = pitch.to_pixels(rem);
                let x = |lane: usize| bounds.left() + step * lane + step * 0.5;
                let y = bounds.top() + t.layout.control_height.to_pixels(rem) * 0.5;
                let dot = point(x(self.lane), y);
                let bottom = bounds.bottom();
                for &at in &self.through {
                    window.paint_quad(fill(
                        Bounds::new(
                            point(x(at) - t.graph.ring * 0.5, bounds.top()),
                            size(t.graph.ring, bounds.size.height),
                        ),
                        ink(at),
                    ));
                }
                if !first {
                    window.paint_quad(fill(
                        Bounds::new(
                            point(dot.x - t.graph.ring * 0.5, bounds.top()),
                            size(t.graph.ring, y - bounds.top()),
                        ),
                        ink(self.lane),
                    ));
                }
                for &parent in &self.parents {
                    let mut path = PathBuilder::stroke(t.graph.ring);
                    path.move_to(dot);
                    let turn = (y + step).min(bottom);
                    path.cubic_bezier_to(
                        point(x(parent), turn),
                        point(dot.x, turn),
                        point(x(parent), y),
                    );
                    path.line_to(point(x(parent), bottom));
                    if let Ok(path) = path.build() {
                        window.paint_path(path, ink(parent));
                    }
                }
                let diameter = t.graph.timeline_dot.to_pixels(rem);
                let disc = |side: gpui_kit::Pixels, color: gpui_kit::Hsla| {
                    fill(
                        Bounds::new(
                            point(dot.x - side * 0.5, dot.y - side * 0.5),
                            size(side, side),
                        ),
                        color,
                    )
                    .corner_radii(side * 0.5)
                };
                if first || selected {
                    window.paint_quad(disc(diameter + t.graph.ring * 2., t.graph.halo));
                }
                window.paint_quad(disc(diameter, ink(self.lane)));
            },
        );
        div()
            .relative()
            .flex_shrink_0()
            .w(width)
            .child(track.absolute().size_full())
            .into_any_element()
    }
}

impl CodeView {
    pub(super) fn git_history(&self, repo: &Repository, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let mut list = v_flex().w_full().min_w_0().items_start();
        let current = repo.rows.first();
        if repo.history.is_empty() {
            let message = if current.is_some_and(|row| row.commit.is_some()) {
                "Git couldn’t read this history. Refresh to try again."
            } else {
                "This folder has no commits yet. Saved commits will appear here."
            };
            return list.child(agents::caption(message, cx)).into_any_element();
        }
        let topic = current.and_then(|row| row.branch.as_deref()).map_or_else(
            || "this folder".to_owned(),
            |name| visible(name).into_owned(),
        );
        list = list.child(div().w_full().min_w_0().sovra_text(TextRole::SectionTitle, cx)
            .child(format!("Recent commits on {topic}")))
            .child(agents::caption("Select a commit to see who made it and what came before. Your files stay as they are.", cx)
                .pb(t.space.small));
        let (lanes, segments) = graph(&repo.history);
        for (index, (commit, segment)) in repo.history.iter().zip(segments).enumerate() {
            let selected = self.git_map.commit == Some(index);
            let mut item = v_flex()
                .min_w_0()
                .flex_1()
                .items_start()
                .child(commit_button(commit, index, selected, cx));
            if selected {
                item = item.child(commit_details(repo, commit, index, cx));
            }
            list = list.child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_stretch()
                    .gap(t.space.small)
                    .child(segment.draw(lanes, index == 0, selected, cx))
                    .child(item),
            );
        }
        list.into_any_element()
    }
}

fn commit_button(
    commit: &Commit,
    index: usize,
    selected: bool,
    cx: &Context<CodeView>,
) -> AnyElement {
    let t = design::tokens(cx);
    let mut detail = Vec::new();
    if index == 0 {
        detail.push("Current commit");
    }
    if commit.parents.len() > 1 {
        detail.push("Merge");
    }
    detail.push(short(&commit.id));
    if !commit.author.is_empty() {
        detail.push(&commit.author);
    }
    if let Some(day) = commit.date.split_whitespace().next() {
        detail.push(day);
    }
    let detail = detail.join(" · ");
    let subject = if commit.subject.is_empty() {
        "Untitled commit"
    } else {
        &commit.subject
    };
    let action = if selected {
        "Hide details"
    } else {
        "Show details"
    };
    let mut title = div().w_full().min_w_0().sovra_text(TextRole::Body, cx);
    title = if selected {
        title.whitespace_normal()
    } else {
        title.truncate()
    };
    design::button(format!("code-git-commit-{index}"), "", cx)
        .ghost()
        .w_full()
        .min_w_0()
        .h_auto()
        .py(t.space.small)
        .selected(selected)
        .toggled(selected)
        .accessibility_label(format!("{action} for {subject}. {detail}"))
        .tooltip(subject.to_owned())
        .child(
            v_flex()
                .min_w_0()
                .flex_1()
                .items_start()
                .child(title.child(subject.to_owned()))
                .child(agents::caption(detail, cx)),
        )
        .child(
            Icon::new(if selected {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })
            .small(),
        )
        .on_click(cx.listener(move |view, _, _, cx| {
            view.git_map.commit = (!selected).then_some(index);
            cx.notify();
        }))
        .into_any_element()
}

fn commit_details(
    repo: &Repository,
    commit: &Commit,
    index: usize,
    cx: &Context<CodeView>,
) -> AnyElement {
    let t = design::tokens(cx);
    let parents = if commit.parents.is_empty() {
        "No recorded parent commit".to_owned()
    } else {
        let ids = commit
            .parents
            .iter()
            .map(|s| short(s))
            .collect::<Vec<_>>()
            .join(" · ");
        format!("Previous commits · {ids}")
    };
    let mut actions = h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .gap(t.space.small)
        .child(copy_button(
            index,
            "commit",
            "Copy ID",
            commit.id.clone(),
            cx,
        ));
    if repo
        .rows
        .iter()
        .any(|row| row.commit.as_ref() == Some(&commit.id))
    {
        let hash = commit.id.clone();
        actions = actions.child(
            design::button(format!("code-git-here-{index}"), "See branches", cx)
                .small()
                .tooltip("Show folders and branches pointing to this commit")
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.git_map.history = false;
                    view.git_map.filter = Filter::All;
                    view.git_map
                        .search
                        .update(cx, |search, cx| search.set_value(hash.clone(), window, cx));
                    view.git_map.reset_results();
                    view.git_map.scroll.set_offset(gpui_kit::Point::default());
                    cx.notify();
                })),
        );
    }
    v_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.small)
        .p(t.space.small)
        .sovra_surface(Surface::Subtle, cx)
        .child(agents::caption(
            format!("{} · {}", commit.author, commit.date),
            cx,
        ))
        .child(note(format!("code-git-parents-{index}"), parents, cx))
        .child(actions)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(id: &str, parents: &[&str]) -> Commit {
        Commit {
            id: id.to_owned(),
            parents: parents.iter().copied().map(str::to_owned).collect(),
            subject: String::new(),
            date: String::new(),
            author: String::new(),
        }
    }

    #[test]
    fn merge_splits_and_rejoins_at_the_real_shared_parent() {
        let (lanes, rows) = graph(&[
            commit("merge", &["a", "b"]),
            commit("b", &["base"]),
            commit("a", &["base"]),
            commit("base", &["outside"]),
        ]);
        assert_eq!(lanes, 2);
        assert_eq!(rows[0].parents, [0, 1]);
        assert_eq!(rows[1].lane, 1);
        assert_eq!(rows[1].through, [0]);
        assert_eq!(rows[2].through, [1]);
        assert_eq!(rows[2].parents, [1]);
        assert_eq!(rows[3].lane, 1);
        assert_eq!(rows[3].parents, Vec::<usize>::new());
    }

    #[test]
    fn matching_short_hashes_and_truncation_do_not_invent_history() {
        let (lanes, rows) = graph(&[
            commit("latest", &["00000000b", "00000000a", "missing"]),
            commit("00000000a", &[]),
            commit("00000000b", &[]),
        ]);
        assert_eq!(lanes, 2);
        assert_eq!(rows[1].lane, 1);
        assert_eq!(rows[2].lane, 0);
        assert_eq!(rows[2].through, Vec::<usize>::new());
    }
}
