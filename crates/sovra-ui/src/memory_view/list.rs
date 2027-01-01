//! The list of what is saved: looked through while typing, newest first, one
//! line for each detail. Under it are the parts that are needed less often.

use super::*;
use gpui_kit::component::checkbox::Checkbox;
use sovra_core::{Fact, Timestamp};

/// What someone could say first. Pressing one writes it in the box.
const EXAMPLES: [&str; 2] = ["I prefer short answers", "My sister’s name is Maya"];

/// A detail can run over several lines; in the list it takes one.
pub(super) fn one_line(words: &str) -> SharedString {
    words
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .into()
}

/// "1 detail" or "12 details".
pub(super) fn details(count: usize) -> String {
    if count == 1 {
        "1 detail".into()
    } else {
        format!("{count} details")
    }
}

impl MemoryView {
    /// When something was saved, as it is said now.
    pub(super) fn when(&self, stamp: Timestamp) -> String {
        exploration::when_words(stamp, crate::shell::wall_time(), &self.zone)
    }

    /// Whether the list shows less than everything.
    pub(super) fn narrowed(&self) -> bool {
        !self.query.search.is_empty() || self.query.subject.is_some() || self.query.source.is_some()
    }

    pub(super) fn main_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        v_flex()
            .id("memory-page")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.large)
            .child(self.summary(cx))
            .child(self.note_box(cx))
            .child(self.remembering_switch(cx))
            .child(self.everything_saved(cx))
            .child(self.more_parts(cx))
            .into_any_element()
    }

    fn everything_saved(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let list = self.saved_list(cx);
        let inside = if self.open.is_some() && self.beside() {
            h_flex()
                .w_full()
                .min_w_0()
                .items_start()
                .gap(t.space.medium)
                .child(div().flex_1().min_w_0().child(list))
                .child(div().flex_1().min_w_0().child(self.detail_pane(true, cx)))
                .into_any_element()
        } else {
            list
        };
        parts::part(
            "memory-saved",
            "memory-saved-title",
            Part::List.title(),
            None,
            cx,
        )
        .child(
            v_flex()
                .relative()
                .w_full()
                .min_w_0()
                .gap(t.space.small)
                .child(self.list_probe(cx))
                .child(inside),
        )
        .into_any_element()
    }

    fn saved_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        v_flex()
            .id("memory-list")
            .test_support()
            .role(Role::Group)
            .aria_label("The details")
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(
                div()
                    .id("memory-search-input")
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .px(t.space.small)
                    .child(
                        Input::new(&self.search)
                            .prefix(Icon::new(IconName::Search).size(t.board.icon_small))
                            .cleanable(true)
                            .aria_label("Search what is saved about you"),
                    ),
            )
            .children(self.narrowing(cx))
            .children(
                self.said_at(Spot::List, cx)
                    .map(|said| div().w_full().px(t.space.small).child(said)),
            )
            .children(self.came_in(cx))
            .child(self.list_state(cx))
            .child(
                v_flex()
                    .id("memory-cards")
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.hair)
                    .children(
                        self.list
                            .page
                            .facts
                            .iter()
                            .enumerate()
                            .map(|(index, fact)| self.saved_line(fact, index, cx)),
                    ),
            )
            .child(self.turn_pages(cx))
            .into_any_element()
    }

    /// What narrows the list besides the words in its search box, each with
    /// the press that takes it away.
    fn narrowing(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut shown = Vec::new();
        if let Some(subject) = &self.query.subject {
            let words = format!("Only what mentions {}", said_name(subject));
            shown.push(parts::quiet(
                "memory-subject-filter",
                words,
                Some(
                    design::in_sight(
                        Self::quiet_press("memory-clear-subject", "Show everything", cx).on_click(
                            cx.listener(|view, _, _, cx| {
                                view.query.subject = None;
                                view.load(cx);
                            }),
                        ),
                    )
                    .into_any_element(),
                ),
                cx,
            ));
        }
        if let Some(source) = &self.query.source {
            let id = source.clone();
            let presses = h_flex()
                .min_w_0()
                .flex_wrap()
                .gap(design::tokens(cx).space.medium)
                .child(design::in_sight(
                    Self::quiet_press("memory-filter-source-open", "Read that record", cx)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.read_record(id.clone(), cx);
                        })),
                ))
                .child(design::in_sight(
                    Self::quiet_press("memory-clear-source", "Show everything", cx).on_click(
                        cx.listener(|view, _, _, cx| {
                            view.query.source = None;
                            view.load(cx);
                        }),
                    ),
                ));
            shown.push(parts::quiet(
                "memory-source-filter",
                "Only what comes from one original record",
                Some(presses.into_any_element()),
                cx,
            ));
        }
        if self.query.include_history {
            shown.push(parts::quiet(
                "memory-history-on",
                "Corrected and removed details are here too",
                Some(
                    design::in_sight(
                        Self::quiet_press("memory-history-off", "Leave them out", cx).on_click(
                            cx.listener(|view, _, _, cx| {
                                view.query.include_history = false;
                                view.load(cx);
                            }),
                        ),
                    )
                    .into_any_element(),
                ),
                cx,
            ));
        }
        shown
    }

    /// New details were saved while an older page, or a search, was open. The
    /// list does not move under the reader.
    fn came_in(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let words = if self.capture.new_details {
            "Something new was saved about you."
        } else if self.capture.elsewhere {
            "Something was changed somewhere else."
        } else {
            return None;
        };
        let t = design::tokens(cx);
        let show = Self::quiet_press("memory-show-newest", "Show the newest", cx).on_click(
            cx.listener(|view, _, _, cx| {
                view.duplicates = None;
                view.reach.set(Reach::IfAbove);
                view.load(cx);
            }),
        );
        Some(
            div()
                .w_full()
                .px(t.space.small)
                .child(Self::tells("memory-new-details", words, show, cx))
                .into_any_element(),
        )
    }

    /// How many there are, that they are looked for, that none match, or that
    /// they could not be loaded. It is one of these at a time.
    pub(super) fn list_state(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        if let Some(error) = &self.list.error {
            return parts::problem(
                "memory-list-error",
                format!("What is saved could not be shown. {}", plain_reason(error)),
                Some(
                    design::in_sight(
                        Self::quiet_press("memory-list-retry", "Try again", cx)
                            .on_click(cx.listener(|view, _, _, cx| view.refresh(cx))),
                    )
                    .into_any_element(),
                ),
                cx,
            );
        }
        let around = |line: AnyElement| {
            div()
                .w_full()
                .min_w_0()
                .px(t.space.small)
                .child(line)
                .into_any_element()
        };
        if self.list.loading && (!self.listed || self.list.page.facts.is_empty()) {
            let words = if self.query.search.is_empty() {
                "Looking up what is saved…".to_owned()
            } else {
                format!("Looking for “{}”…", self.query.search)
            };
            return around(Self::status_line("memory-list-loading", words, cx));
        }
        if !self.listed {
            return around(Self::status_line(
                "memory-list-loading",
                "Looking up what is saved…",
                cx,
            ));
        }
        if self.list.page.facts.is_empty() {
            return if self.narrowed() {
                self.no_match(cx)
            } else {
                self.nothing_yet(cx)
            };
        }
        around(Self::status_line("memory-count", self.count_words(), cx))
    }

    fn count_words(&self) -> String {
        let shown = self.list.page.facts.len();
        let pages = self.newer.len() + 1;
        let only_page = pages == 1 && self.list.page.next.is_none();
        let mut words = if self.narrowed() {
            match (shown, only_page) {
                (1, true) => "1 detail matches".to_owned(),
                (count, true) => format!("{count} details match"),
                (count, false) => format!("{} that match", details(count)),
            }
        } else {
            let total = self
                .list
                .page
                .overview
                .as_ref()
                .map(|overview| overview.current)
                .filter(|total| !only_page && !self.query.include_history && *total > shown);
            match total {
                Some(total) => format!("{shown} of {}", details(total)),
                None => details(shown),
            }
        };
        words.push_str(", newest first");
        if pages > 1 {
            use std::fmt::Write as _;
            let _ = write!(words, ", page {pages}");
        }
        words
    }

    fn no_match(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut words = if self.query.search.is_empty() {
            "No detail here matches.".to_owned()
        } else {
            format!("No match for “{}”.", self.query.search)
        };
        if let Some(subject) = self
            .query
            .subject
            .as_ref()
            .filter(|_| !self.query.search.is_empty())
        {
            words = format!(
                "No match for “{}” in what mentions {}.",
                self.query.search,
                said_name(subject)
            );
        } else if self.query.source.is_some() && self.query.search.is_empty() {
            words = "No detail that is still used came from this record.".into();
        }
        words.push_str(" The rest is still saved.");
        parts::quiet(
            "memory-empty",
            words,
            Some(
                design::in_sight(
                    Self::quiet_press("memory-clear-search", "Show everything", cx)
                        .on_click(cx.listener(|view, _, window, cx| view.show_all(window, cx))),
                )
                .into_any_element(),
            ),
            cx,
        )
    }

    /// The first use: what Sovra will note, and what a person can say at once.
    fn nothing_yet(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let words = if self.remembering(cx) {
            "Nothing is saved yet. As you chat, Sovra notes what helps it help you: what you like, who matters to you, what you work on and plan. You can also tell it something now, for example:"
        } else {
            "Nothing is saved yet, and Sovra notes nothing while remembering is off. You can still tell it something yourself, for example:"
        };
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(parts::quiet("memory-empty", words, None, cx))
            .child(v_flex().w_full().min_w_0().gap(t.space.hair).children(
                EXAMPLES.iter().enumerate().map(|(index, example)| {
                    parts::row(cx).child(design::in_sight(
                        parts::short(
                            ("memory-example", index),
                            format!("Write “{example}” in the box"),
                            Line {
                                icon: IconName::Quote,
                                state: State::Fine,
                                name: (*example).into(),
                                detail: SharedString::default(),
                                told: None,
                            },
                            false,
                            cx,
                        )
                        .on_click(cx.listener(
                            move |view, _, window, cx| view.take_example(example, window, cx),
                        )),
                    ))
                }),
            ))
            .into_any_element()
    }

    /// Writes an example in the box, ready to be changed. What a person began
    /// there is theirs and stays.
    fn take_example(&mut self, words: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        // The box is at the top, and the examples can stand in another part.
        self.begin_note(window, cx);
        self.to_top();
        self.note.update(cx, |note, cx| {
            if note.value().trim().is_empty() {
                note.set_value(words, window, cx);
            }
        });
    }

    /// Takes away every limit on the list.
    pub(super) fn show_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .update(cx, |search, cx| search.set_value("", window, cx));
        self.query.subject = None;
        self.query.source = None;
        self.load(cx);
    }

    /// The list again, with only what mentions `subject`.
    pub(super) fn show_about(
        &mut self,
        subject: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.search
            .update(cx, |search, cx| search.set_value("", window, cx));
        self.query = MemoryListQuery {
            subject: Some(subject),
            include_history: self.query.include_history,
            ..MemoryListQuery::default()
        };
        self.to_the_list(cx);
    }

    /// The list again, with only what came from one record. What was corrected
    /// or removed since came from it too.
    pub(super) fn show_from(
        &mut self,
        source: EpisodeId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.search
            .update(cx, |search, cx| search.set_value("", window, cx));
        self.query = MemoryListQuery {
            source: Some(source),
            include_history: true,
            ..MemoryListQuery::default()
        };
        self.to_the_list(cx);
    }

    fn to_the_list(&mut self, cx: &mut Context<Self>) {
        self.back_to_page(cx);
        self.hush();
        self.reach.set(Reach::Always);
        self.load(cx);
    }

    fn saved_line(&self, fact: &Fact, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let id = fact.id.clone();
        let when = self.when(fact.created_at);
        let unsaved = self.unsaved(&fact.id, cx);
        let (icon, state, detail, spoken) = if unsaved {
            (
                IconName::PenLine,
                State::Unsaved,
                "Not saved yet".to_owned(),
                format!("Saved {when}. What you changed is not saved yet"),
            )
        } else if fact.stopped_at.is_some() {
            (
                IconName::CircleX,
                State::Fine,
                format!("Removed · {when}"),
                format!("Removed. It was saved {when}"),
            )
        } else if !fact.is_current() {
            (
                IconName::Clock,
                State::Fine,
                format!("Corrected since · {when}"),
                format!("Corrected since. It was saved {when}"),
            )
        } else {
            (
                IconName::Brain,
                State::Fine,
                when.clone(),
                format!("Saved {when}"),
            )
        };
        let here = self.beside() && self.open.as_ref() == Some(&fact.id);
        parts::row(cx)
            .child(design::in_sight(
                parts::short(
                    ("memory-open", index),
                    then(&fact.content, &spoken),
                    Line {
                        icon,
                        state,
                        name: one_line(&fact.content),
                        detail: detail.into(),
                        told: None,
                    },
                    here,
                    cx,
                )
                .on_click(cx.listener(move |view, _, window, cx| {
                    // Escape closes it again, wherever the page is then.
                    view.page_focus.focus(window, cx);
                    view.inspect(id.clone(), cx);
                })),
            ))
            .into_any_element()
    }

    /// Newer and Older. Each page of the list is where it was when a person
    /// comes back to it.
    pub(super) fn turn_pages(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let next = self.list.page.next.clone();
        if next.is_none() && self.newer.is_empty() {
            return gpui_kit::Empty.into_any_element();
        }
        let busy = self.list.loading;
        h_flex()
            .id("memory-pages")
            .test_support()
            .role(Role::Group)
            .aria_label("Pages of the list")
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap(t.space.medium)
            .px(t.space.small)
            .when(self.newer.len() > 1, |pages| {
                pages.child(design::in_sight(
                    Self::quiet_press("memory-newest", "Newest", cx)
                        .disabled(busy)
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.reach.set(Reach::IfAbove);
                            view.load(cx);
                        })),
                ))
            })
            .when(!self.newer.is_empty(), |pages| {
                pages.child(design::in_sight(
                    Self::quiet_press("memory-newer", "Newer", cx)
                        .disabled(busy)
                        .on_click(cx.listener(|view, _, _, cx| view.turn_to_newer(cx))),
                ))
            })
            .children(next.map(|next| {
                design::in_sight(
                    Self::quiet_press("memory-next", "Older", cx)
                        .disabled(busy)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.newer.push(view.query.before.take());
                            view.query.before = Some(next.clone());
                            view.reach.set(Reach::IfAbove);
                            view.refresh(cx);
                        })),
                )
            }))
            .into_any_element()
    }

    fn turn_to_newer(&mut self, cx: &mut Context<Self>) {
        if let Some(newer) = self.newer.pop() {
            self.query.before = newer;
            self.reach.set(Reach::IfAbove);
            self.refresh(cx);
        }
    }

    // The quieter end of the page.

    fn more_parts(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let overview = self.list.page.overview.as_ref();
        let names = overview.map_or_else(String::new, |overview| {
            overview
                .subjects
                .iter()
                .take(3)
                .map(|subject| directory::by_itself(&subject.name))
                .collect::<Vec<_>>()
                .join(", ")
        });
        let (lately, lately_state) = self.lately_words();
        let (meaning, meaning_state) = self.meaning_words();
        let lines = [
            (
                "memory-browse-subjects",
                Part::Subjects,
                IconName::Users,
                names,
                State::Fine,
            ),
            (
                "memory-browse-sources",
                Part::Records,
                IconName::FileText,
                "What was said, word for word".to_owned(),
                State::Fine,
            ),
            (
                "memory-open-picture",
                Part::Picture,
                IconName::Workflow,
                "As a picture".to_owned(),
                State::Fine,
            ),
            (
                "memory-open-repeats",
                Part::Repeats,
                IconName::Copy,
                "What is saved twice".to_owned(),
                State::Fine,
            ),
            (
                "memory-activity-toggle",
                Part::Lately,
                IconName::Clock,
                lately,
                lately_state,
            ),
            (
                "memory-open-meaning",
                Part::Meaning,
                IconName::Sparkles,
                meaning,
                meaning_state,
            ),
        ];
        parts::part(
            "memory-more",
            "memory-more-title",
            "More about what is saved",
            None,
            cx,
        )
        .children(lines.into_iter().map(|(id, part, icon, detail, state)| {
            let spoken = if detail.is_empty() {
                part.title().to_owned()
            } else {
                format!("{}. {detail}", part.title())
            };
            parts::row(cx).child(design::in_sight(
                parts::short(
                    id,
                    spoken,
                    Line {
                        icon,
                        state,
                        name: part.title().into(),
                        detail: detail.into(),
                        told: None,
                    },
                    false,
                    cx,
                )
                .on_click(cx.listener(move |view, _, window, cx| view.open_part(part, window, cx))),
            ))
        }))
        .child(
            v_flex()
                .w_full()
                .min_w_0()
                .pt(t.space.small)
                .gap(t.space.medium)
                .child(self.training_mark(cx))
                .child(self.history_mark(cx)),
        )
        .into_any_element()
    }

    fn history_mark(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.hair)
            .px(t.space.small)
            .child(
                Checkbox::new("memory-history")
                    .cursor_pointer()
                    .label("Include corrected and removed details")
                    .checked(self.query.include_history)
                    .on_click(cx.listener(|view, on: &bool, _, cx| {
                        view.query.include_history = *on;
                        view.load(cx);
                    })),
            )
            .child(parts::caption(
                "memory-history-what",
                "They then stand in the list above, marked. Sovra does not use them.",
                cx,
            ))
            .into_any_element()
    }
}

/// The store calls the person it is about "user".
pub(super) fn said_name(subject: &str) -> String {
    if subject.eq_ignore_ascii_case("user") {
        "you".into()
    } else {
        subject.to_owned()
    }
}
