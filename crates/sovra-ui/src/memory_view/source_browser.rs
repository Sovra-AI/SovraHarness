//! Original records: what was said or written, word for word. They can be read
//! whether or not a detail was learned from them.

use super::*;
use gpui_kit::component::checkbox::Checkbox;
use list::details;
use sovra_core::{
    EpisodeKind, MemoryJobState, MemorySourceMetadata, MemorySourceOrigin, MemorySourceRecord,
    MemorySourceScope, MemorySourceSummary,
};

impl MemoryView {
    pub(super) fn load_sources(&mut self, query: MemorySourceQuery, cx: &mut Context<Self>) {
        self.source_stop = None;
        self.source_query = query.clone();
        self.read(MemoryAction::ListSources(query), cx);
    }

    pub(super) fn search_sources(&mut self, cx: &mut Context<Self>) {
        self.load_sources(
            MemorySourceQuery {
                fact: self.source_query.fact.clone(),
                search: search_words(&self.source_search, cx),
                include_stopped: self.source_query.include_stopped,
                ..MemorySourceQuery::default()
            },
            cx,
        );
    }

    pub(super) fn source_library(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let behind = self.supporting.as_ref();
        let (title, what, back) = if behind.is_some() {
            (
                "The records behind this detail",
                "What was said or written when this detail was saved, or when it came up again. Read it to see whether the detail is right.",
                Self::back("memory-sources-back-detail", "Back to the detail", cx)
                    .on_click(cx.listener(|view, _, _, cx| view.back_to_supported(cx))),
            )
        } else {
            (
                Part::Records.title(),
                "What you and your helpers said, word for word, newest first. Not everything here became a saved detail, and not everything said is still true.",
                Self::back_to_all("memory-sources-close", cx),
            )
        };
        v_flex()
            .id("memory-source-library")
            .test_support()
            .role(Role::Group)
            .aria_label(title)
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .child(Self::head(vec![back], "memory-part-title", title, cx))
            .children(behind.map(|detail| {
                let words = SharedString::from(&detail.label);
                div()
                    .id("memory-supported-detail")
                    .test_support()
                    .role(Role::Paragraph)
                    .aria_label(words.clone())
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Item, cx)
                    .child(design::paragraph(words))
            }))
            .child(parts::caption("memory-sources-what", what, cx))
            .child(
                div()
                    .id("memory-sources-input")
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .child(
                        Input::new(&self.source_search)
                            .prefix(Icon::new(IconName::Search).size(t.board.icon_small))
                            .cleanable(true)
                            .aria_label("Search the original records"),
                    ),
            )
            .children(self.sources_state(cx))
            .child(
                v_flex().w_full().min_w_0().gap(t.space.hair).children(
                    self.state
                        .sources
                        .sources
                        .iter()
                        .enumerate()
                        .map(|(index, source)| self.record_line(index, source, cx)),
                ),
            )
            .child(self.turn_sources(cx))
            .child(
                Checkbox::new("memory-sources-stopped")
                    .cursor_pointer()
                    .label("Include records Sovra no longer uses")
                    .checked(self.source_query.include_stopped)
                    .on_click(cx.listener(|view, on: &bool, _, cx| {
                        view.source_query.include_stopped = *on;
                        view.search_sources(cx);
                    })),
            )
            .into_any_element()
    }

    fn sources_state(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some(problem) = self.not_opened("The records", cx) {
            return Some(problem);
        }
        if self.fetching() {
            return Some(Self::status_line(
                "memory-sources-loading",
                "Looking up the records…",
                cx,
            ));
        }
        if !self.state.sources.sources.is_empty() {
            return None;
        }
        let query = &self.source_query;
        if !query.search.is_empty() {
            return Some(parts::quiet(
                "memory-sources-empty",
                format!("No match for “{}”.", query.search),
                Some(
                    design::in_sight(
                        Self::quiet_press("memory-sources-all", "Show all records", cx).on_click(
                            cx.listener(|view, _, window, cx| {
                                view.source_search
                                    .update(cx, |input, cx| input.set_value("", window, cx));
                                view.search_sources(cx);
                            }),
                        ),
                    )
                    .into_any_element(),
                ),
                cx,
            ));
        }
        let words = if query.before.is_some() {
            "There are no older records."
        } else if query.fact.is_some() && !query.include_stopped {
            "No record that Sovra still uses stands behind this detail. It can come from before records were kept, or from one that Sovra was told to stop using."
        } else if query.fact.is_some() {
            "No record was kept for this detail."
        } else {
            "No records yet. What you say in a chat while remembering is on, and what you write here yourself, is kept word for word."
        };
        Some(parts::quiet("memory-sources-empty", words, None, cx))
    }

    fn record_line(
        &self,
        index: usize,
        source: &MemorySourceSummary,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = source.id.clone();
        let words = if source.shortened {
            format!("{}…", source.excerpt)
        } else {
            source.excerpt.clone()
        };
        let (state_words, state) = record_state(&source.metadata);
        let mut about = format!(
            "{} · {} · {}",
            kind_label(source.kind),
            self.when(source.occurred_at),
            learned(&source.metadata)
        );
        if let Some(state_words) = state_words {
            about.push_str(" · ");
            about.push_str(state_words);
        }
        parts::row(cx)
            .child(design::in_sight(
                parts::line(
                    ("memory-source-open", index),
                    then(&words, &about),
                    Line {
                        icon: kind_icon(source.kind),
                        state,
                        name: list::one_line(&words),
                        detail: about.clone().into(),
                        told: Some(parts::Told {
                            id: ("memory-source-meta", index).into(),
                            role: Role::Note,
                            words: about.into(),
                        }),
                    },
                    false,
                    cx,
                )
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.page_focus.focus(window, cx);
                    view.read_record(id.clone(), cx);
                })),
            ))
            .into_any_element()
    }

    fn turn_sources(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let next = self.state.sources.next.clone();
        let older = self.source_query.before.is_some();
        h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap(t.space.medium)
            .when(older, |paging| {
                paging.child(design::in_sight(
                    Self::quiet_press("memory-sources-newest", "Newest", cx)
                        .disabled(self.fetching())
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.to_top();
                            view.search_sources(cx);
                        })),
                ))
            })
            .children(next.map(|next| {
                design::in_sight(
                    Self::quiet_press("memory-sources-next", "Older", cx)
                        .disabled(self.fetching())
                        .on_click(cx.listener(move |view, _, _, cx| {
                            let mut query = view.source_query.clone();
                            query.before = Some(next.clone());
                            view.to_top();
                            view.load_sources(query, cx);
                        })),
                )
            }))
            .into_any_element()
    }

    /// One record in the place of what showed. The way back is there from the
    /// first moment, also when the record cannot be opened.
    pub(super) fn record_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let back = if self.from_chat {
            Self::quiet_press("memory-close-source", "See everything about you", cx).on_click(
                cx.listener(|view, _, _, cx| {
                    view.back_to_page(cx);
                    view.load(cx);
                }),
            )
        } else {
            Self::back("memory-close-source", self.part.way_back(), cx)
                .on_click(cx.listener(|view, _, _, cx| view.close_record(cx)))
        };
        let page = v_flex()
            .id("memory-original-source")
            .test_support()
            .role(Role::Group)
            .aria_label("Original record")
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .child(Self::head(
                vec![back],
                "memory-part-title",
                "Original record",
                cx,
            ));
        if let Some(problem) = self.not_opened("This record", cx) {
            return page.child(problem).into_any_element();
        }
        let found = self
            .state
            .source
            .as_ref()
            .filter(|record| self.reading.as_ref() == Some(&record.episode.id));
        match found {
            Some(record) => self.record_read(page, record, cx),
            None => page
                .children(self.said_at(Spot::Record, cx))
                .child(Self::status_line(
                    "memory-loading",
                    "Opening the record…",
                    cx,
                ))
                .into_any_element(),
        }
    }

    fn record_read(
        &self,
        page: impl gpui_kit::ParentElement + IntoElement,
        record: &MemorySourceRecord,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const MORE: &str = "More about where this comes from";
        let t = design::tokens(cx);
        let source = &record.episode;
        let metadata = &record.metadata;
        let id = source.id.clone();
        let content = SharedString::from(&source.content);
        let asked = self.source_stop.as_ref() == Some(&id);
        let mut actions = h_flex().w_full().min_w_0().flex_wrap().gap(t.space.small);
        if metadata.detail_count.is_some_and(|count| count > 0) {
            let source_id = id.clone();
            actions = actions.child(design::in_sight(
                design::calm_button("memory-source-details", "See what was learned from it", cx)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.show_from(source_id.clone(), window, cx);
                    })),
            ));
        }
        if metadata.revoked_at.is_none() && !asked {
            let stop_id = id.clone();
            actions = actions.child(design::in_sight(
                design::resting(
                    design::calm_button("memory-stop-source", "Stop using this record", cx),
                    self.changes.loading,
                    cx,
                )
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.hush();
                    view.source_stop = Some(stop_id.clone());
                    cx.notify();
                })),
            ));
        }
        let scope = match metadata.scope {
            MemorySourceScope::Private => "It is only for you.",
            MemorySourceScope::Unknown => "Whether it may be shared was not written down.",
        };
        let version = metadata
            .version
            .map(|version| format!(" It is version {version} of the record."))
            .unwrap_or_default();
        let kept = format!(
            "It was kept as: {}. {scope}{version}",
            kind_label(source.kind).to_lowercase()
        );
        page.children(self.changed_elsewhere(cx))
            .child(parts::caption(
                "memory-source-origin",
                format!(
                    "{}, {} ({})",
                    author(source.kind, metadata),
                    exploration::date(source.occurred_at, &self.zone),
                    self.zone.label(source.occurred_at)
                ),
                cx,
            ))
            .child(
                div()
                    .id("memory-source")
                    .test_support()
                    .role(Role::Paragraph)
                    .aria_label(content.clone())
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Reading, cx)
                    .child(design::paragraph(content)),
            )
            .child(parts::caption(
                "memory-source-detail-count",
                sentence(&learned(metadata)),
                cx,
            ))
            .children(
                record_state(metadata)
                    .0
                    .map(|words| parts::caption("memory-source-status", sentence(words), cx)),
            )
            .child(actions)
            .children(asked.then(|| self.asks_to_stop(id, cx)))
            .children(self.said_at(Spot::Record, cx))
            .child(
                self.fold("memory-more-source", MORE, cx)
                    .when(self.more_open, |fold| {
                        fold.child(
                            crate::knowledge_view::parts::inside("memory-more-inside", MORE, cx)
                                .child(parts::caption("memory-source-scope", kept, cx)),
                        )
                    }),
            )
            .into_any_element()
    }

    fn asks_to_stop(&self, id: EpisodeId, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let stopping = self.changes.loading && matches!(self.sent, Some(Sent::StopRecord(_)));
        v_flex()
            .id("memory-stop-source-question")
            .test_support()
            .role(Role::Group)
            .aria_label("Stop using this record?")
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(Self::status_line(
                "memory-stop-source-what",
                "Stop using this record? Sovra then no longer uses it, or the details that came from it. You can still read it here, and the chat stays as it is.",
                cx,
            ))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(design::in_sight(
                        design::resting(
                            design::calm_button(
                                "memory-confirm-stop-source",
                                if stopping {
                                    "Stopping…"
                                } else {
                                    "Yes, stop using it"
                                },
                                cx,
                            )
                            .text_color(cx.theme().danger),
                            self.changes.loading,
                            cx,
                        )
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.change(MemoryAction::StopSource(id.clone()), cx);
                        })),
                    ))
                    .child(design::in_sight(
                        design::resting(
                            design::calm_button("memory-cancel-stop-source", "Keep using it", cx),
                            stopping,
                            cx,
                        )
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.source_stop = None;
                            view.unsay(Spot::Record, cx);
                            cx.notify();
                        })),
                    )),
            )
            .into_any_element()
    }
}

/// How many details came of it.
fn learned(metadata: &MemorySourceMetadata) -> String {
    match metadata.detail_count {
        None => "it is not known what was learned from it".into(),
        Some(0) => "nothing was learned from it".into(),
        Some(count) => format!("{} came from it", details(count)),
    }
}

/// How the record stands, when that is something to know.
fn record_state(metadata: &MemorySourceMetadata) -> (Option<&'static str>, State) {
    if metadata.revoked_at.is_some() {
        return (Some("Sovra no longer uses it"), State::Fine);
    }
    match metadata.processing {
        Some(MemoryJobState::Pending) => (Some("waiting to be read"), State::Fine),
        Some(MemoryJobState::Processing) => (Some("being read now"), State::Fine),
        Some(MemoryJobState::Failed) => (Some("it could not be read for details"), State::Failed),
        Some(MemoryJobState::Cancelled) => (
            Some("not read for details, because remembering was switched off"),
            State::Fine,
        ),
        Some(MemoryJobState::Complete) | None => (None, State::Fine),
    }
}

/// Who it is from, as far as that was written down.
fn author(kind: EpisodeKind, metadata: &MemorySourceMetadata) -> String {
    match (kind, metadata.origin) {
        (EpisodeKind::Note, MemorySourceOrigin::UserStatement) => "You wrote this yourself".into(),
        (EpisodeKind::UserMessage, MemorySourceOrigin::UserStatement) => {
            "You said this in a chat".into()
        }
        (_, MemorySourceOrigin::LegacyUnknown) => {
            format!("{}. Who it is from was not written down", kind_label(kind))
        }
        (_, _) => metadata.author_label(),
    }
}

fn kind_label(kind: EpisodeKind) -> &'static str {
    match kind {
        EpisodeKind::UserMessage => "Chat message",
        EpisodeKind::AgentMessage => "Helper reply",
        EpisodeKind::Note => "Your own note",
        EpisodeKind::ToolCall => "What a helper did",
        EpisodeKind::ToolResult => "What a helper found",
    }
}

fn kind_icon(kind: EpisodeKind) -> IconName {
    match kind {
        EpisodeKind::UserMessage => IconName::MessageCircle,
        EpisodeKind::AgentMessage => IconName::Bot,
        EpisodeKind::Note => IconName::PenLine,
        EpisodeKind::ToolCall => IconName::Wrench,
        EpisodeKind::ToolResult => IconName::Search,
    }
}
