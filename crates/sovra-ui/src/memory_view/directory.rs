//! Every person, place and project that a saved detail mentions, each with how
//! many do.

use super::*;
use list::details;

impl MemoryView {
    pub(super) fn load_subjects(&mut self, query: MemorySubjectQuery, cx: &mut Context<Self>) {
        self.subject_query = query.clone();
        self.read(MemoryAction::ListSubjects(query), cx);
    }

    pub(super) fn search_subjects(&mut self, cx: &mut Context<Self>) {
        self.load_subjects(
            MemorySubjectQuery {
                search: search_words(&self.subject_search, cx),
                ..MemorySubjectQuery::default()
            },
            cx,
        );
    }

    pub(super) fn subject_directory(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let query = &self.subject_query;
        let from_start = query.search.is_empty() && query.after.is_none();
        let most = if from_start {
            self.most_mentioned(cx)
        } else {
            None
        };
        let names = self.state.subjects.subjects.iter().enumerate();
        v_flex()
            .id("memory-subject-directory")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .child(parts::caption(
                "memory-subjects-what",
                "These names come up in what is saved about you. Press one to see what mentions it.",
                cx,
            ))
            .children(most)
            .child(
                div()
                    .id("memory-subjects-input")
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .child(
                        Input::new(&self.subject_search)
                            .prefix(Icon::new(IconName::Search).size(t.board.icon_small))
                            .cleanable(true)
                            .aria_label("Find a person, place or project"),
                    ),
            )
            .children(self.subjects_state(cx))
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.hair)
                    .children(names.map(|(index, subject)| {
                        let name = subject.name.clone();
                        let shown = by_itself(&subject.name);
                        let count = details(subject.details);
                        parts::row(cx).child(design::in_sight(
                            parts::short(
                                ("memory-subject-open", index),
                                format!("{shown}. {count}"),
                                Line {
                                    icon: IconName::Tag,
                                    state: State::Fine,
                                    name: shown.into(),
                                    detail: count.into(),
                                    told: None,
                                },
                                false,
                                cx,
                            )
                            .on_click(cx.listener(
                                move |view, _, window, cx| {
                                    view.show_about(name.clone(), window, cx);
                                },
                            )),
                        ))
                    })),
            )
            .child(self.turn_subjects(cx))
    }

    /// The names that come up most, each a press away. With only a few names,
    /// the list of all of them says the same.
    fn most_mentioned(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = design::tokens(cx);
        let overview = self
            .list
            .page
            .overview
            .as_ref()
            .filter(|overview| overview.more_subjects)?;
        Some(
            v_flex()
                .id("memory-subjects")
                .test_support()
                .role(Role::Group)
                .aria_label("Mentioned most")
                .w_full()
                .min_w_0()
                .gap(t.space.small)
                .child(parts::section_title(
                    "memory-subjects-most",
                    "Mentioned most",
                    cx,
                ))
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .gap(t.space.small)
                        .children(
                            overview
                                .subjects
                                .iter()
                                .enumerate()
                                .map(|(index, subject)| {
                                    let name = subject.name.clone();
                                    let shown = by_itself(&subject.name);
                                    design::in_sight(
                                        design::calm_button(
                                            ("memory-subject", index),
                                            format!("{shown} · {}", subject.details),
                                            cx,
                                        )
                                        .max_w_full()
                                        .accessibility_label(format!(
                                            "{shown}. {}",
                                            details(subject.details)
                                        ))
                                        .on_click(
                                            cx.listener(move |view, _, window, cx| {
                                                view.show_about(name.clone(), window, cx);
                                            }),
                                        ),
                                    )
                                }),
                        ),
                )
                .into_any_element(),
        )
    }

    fn subjects_state(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some(problem) = self.not_opened("The names", cx) {
            return Some(problem);
        }
        if self.fetching() {
            return Some(Self::status_line(
                "memory-subjects-loading",
                "Looking up the names…",
                cx,
            ));
        }
        if !self.state.subjects.subjects.is_empty() {
            return None;
        }
        let query = &self.subject_query;
        if query.search.is_empty() && query.after.is_none() {
            return Some(parts::quiet(
                "memory-subjects-empty",
                "No names yet. They appear here when a saved detail mentions a person, place or project.",
                None,
                cx,
            ));
        }
        let words = if query.search.is_empty() {
            "There are no more names.".to_owned()
        } else {
            format!("No match for “{}”.", query.search)
        };
        Some(parts::quiet(
            "memory-subjects-empty",
            words,
            Some(
                design::in_sight(
                    Self::quiet_press("memory-subjects-all", "Show all names", cx).on_click(
                        cx.listener(|view, _, window, cx| {
                            view.subject_search
                                .update(cx, |input, cx| input.set_value("", window, cx));
                            view.search_subjects(cx);
                        }),
                    ),
                )
                .into_any_element(),
            ),
            cx,
        ))
    }

    fn turn_subjects(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let next = self.state.subjects.next.clone();
        let later = self.subject_query.after.is_some();
        h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap(t.space.medium)
            .when(later, |paging| {
                paging.child(design::in_sight(
                    Self::quiet_press("memory-subjects-start", "From the start", cx)
                        .disabled(self.fetching())
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.to_top();
                            view.search_subjects(cx);
                        })),
                ))
            })
            .children(next.map(|next| {
                design::in_sight(
                    Self::quiet_press("memory-subjects-next", "More names", cx)
                        .disabled(self.fetching())
                        .on_click(cx.listener(move |view, _, _, cx| {
                            let mut query = view.subject_query.clone();
                            query.after = Some(next.clone());
                            view.to_top();
                            view.load_subjects(query, cx);
                        })),
                )
            }))
            .into_any_element()
    }
}

/// A name as it stands by itself. Only the word for the person changes: other
/// names are written as they were said.
pub(super) fn by_itself(subject: &str) -> String {
    let said = list::said_name(subject);
    if said == "you" { "You".into() } else { said }
}
