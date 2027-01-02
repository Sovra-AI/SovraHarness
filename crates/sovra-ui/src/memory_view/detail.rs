//! One saved detail: its words, putting it right, removing and sharing it, and
//! where it comes from. It opens beside the list where there is room, and in
//! the place of the page otherwise.

use super::*;
use sovra_core::group::GroupCommand;
use sovra_core::{EpisodeKind, MemoryConnectionReason, MemoryDetail, MemorySourceQuery};

/// The group a detail can be shared with, and what this person is called there.
struct ShareWith {
    group: String,
    /// This computer is in no other group, so there is nothing to choose.
    only: bool,
    your_name: String,
}

/// Why there is nothing to share with.
enum NoShare {
    NoGroup,
    /// The person is in this group and may only read there.
    OnlyReads(String),
}

impl MemoryView {
    fn section(
        id: &'static str,
        title_id: &'static str,
        title: &'static str,
        cx: &Context<Self>,
    ) -> impl gpui_kit::ParentElement + IntoElement + use<> {
        let t = design::tokens(cx);
        v_flex()
            .id(id)
            .test_support()
            .role(Role::Group)
            .aria_label(title)
            .w_full()
            .min_w_0()
            .items_start()
            .gap(t.space.small)
            .child(parts::section_title(title_id, title, cx))
    }

    /// The ways back from the open detail. Beside the list there is nothing to
    /// go back to, only something to close.
    fn detail_back(&self, beside: bool, cx: &mut Context<Self>) -> Vec<Button> {
        let mut back = Vec::new();
        if self.from_chat {
            back.push(
                Self::quiet_press("memory-close", "See everything about you", cx).on_click(
                    cx.listener(|view, _, _, cx| {
                        view.close_detail(cx);
                        view.load(cx);
                    }),
                ),
            );
        } else if !beside {
            back.push(
                Self::back("memory-close", self.part.way_back(), cx)
                    .on_click(cx.listener(|view, _, _, cx| view.close_detail(cx))),
            );
        }
        if !self.trail.is_empty() {
            back.push(
                Self::back("memory-trail-back", "Back to the detail before", cx).on_click(
                    cx.listener(|view, _, _, cx| {
                        if let Some(id) = view.trail.pop() {
                            view.step_to(id, cx);
                        }
                    }),
                ),
            );
        }
        back
    }

    pub(super) fn detail_pane(&self, beside: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let back = self.detail_back(beside, cx);
        let close = beside.then(|| {
            design::in_sight(
                design::quiet_icon_button("memory-close", IconName::X, "Close details", cx)
                    .on_click(cx.listener(|view, _, _, cx| view.close_detail(cx))),
            )
        });
        let pane = v_flex()
            .id("memory-detail")
            .test_support()
            .role(Role::Group)
            .aria_label("The open detail")
            .w_full()
            .min_w_0()
            .gap(t.space.large)
            .when(beside, |pane| {
                pane.p(t.space.medium).sovra_surface(Surface::Subtle, cx)
            })
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_start()
                    .gap(t.space.small)
                    .child(div().flex_1().min_w_0().child(Self::head(
                        back,
                        "memory-detail-title",
                        "Saved detail",
                        cx,
                    )))
                    .children(close),
            );
        if let Some(problem) = self.not_opened("This detail", cx) {
            return pane.child(problem).into_any_element();
        }
        let found = self
            .state
            .detail
            .as_ref()
            .filter(|detail| self.open.as_ref() == Some(&detail.fact.id));
        let Some(detail) = found else {
            return pane
                .children(self.said_at(Spot::Detail, cx))
                .child(Self::status_line(
                    "memory-loading",
                    "Opening the detail…",
                    cx,
                ))
                .into_any_element();
        };
        pane.children(self.changed_elsewhere(cx))
            .child(self.words_and_actions(detail, cx))
            .child(self.comes_from(detail, cx))
            .children(self.said_before(detail, cx))
            .children(Self::names_in(detail, cx))
            .child(self.connected_details(detail, cx))
            .child(self.more_about(detail, cx))
            .into_any_element()
    }

    fn words_and_actions(&self, detail: &MemoryDetail, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let fact = &detail.fact;
        let words = SharedString::from(&fact.content);
        let saved = exploration::saved_words(fact.created_at, &self.zone);
        let standing = if fact.stopped_at.is_some() {
            Some(
                "You removed this. Sovra does not use it. It is kept only so that you can look back.",
            )
        } else if !fact.is_current() {
            Some("This is an earlier wording. Sovra uses the one that came after it.")
        } else {
            None
        };
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(
                div()
                    .id("memory-detail-text")
                    .test_support()
                    .role(Role::Paragraph)
                    .aria_label(words.clone())
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Item, cx)
                    .child(design::paragraph(words)),
            )
            .child(parts::caption("memory-learned-date", saved, cx))
            .children(standing.map(|words| parts::caption("memory-standing", words, cx)))
            .children(self.typed_too_late(detail, cx))
            .child(if self.being_put_right(&fact.id) {
                self.editor(cx)
            } else if self.removing.as_ref() == Some(&fact.id) {
                self.asks_to_remove(&fact.id, cx)
            } else if self.sharing.as_ref() == Some(&fact.id) {
                self.share_form(detail, cx)
            } else {
                self.detail_actions(detail, cx)
            })
            .children(self.said_at(Spot::Detail, cx))
            .into_any_element()
    }

    /// Words typed for a detail that was removed or corrected somewhere else in
    /// the meantime. They cannot be saved here any more, and are not lost.
    fn typed_too_late(&self, detail: &MemoryDetail, cx: &mut Context<Self>) -> Option<AnyElement> {
        if detail.fact.is_current() {
            return None;
        }
        let typed = self.drafts.get(&detail.fact.id)?;
        let t = design::tokens(cx);
        let id = detail.fact.id.clone();
        let drop_id = id.clone();
        Some(
            v_flex()
                .w_full()
                .min_w_0()
                .gap(t.space.compact)
                .child(parts::caption(
                    "memory-typed-too-late",
                    format!("You were writing this here, and it is not saved: “{typed}”"),
                    cx,
                ))
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .gap(t.space.medium)
                        .child(design::in_sight(
                            Self::quiet_press(
                                "memory-typed-as-note",
                                "Tell Sovra this instead",
                                cx,
                            )
                            .on_click(cx.listener(
                                move |view, _, window, cx| {
                                    view.tell_instead(&id, window, cx);
                                },
                            )),
                        ))
                        .child(design::in_sight(
                            Self::quiet_press("memory-typed-drop", "Drop it", cx).on_click(
                                cx.listener(move |view, _, _, cx| {
                                    view.drafts.remove(&drop_id);
                                    cx.notify();
                                }),
                            ),
                        )),
                )
                .into_any_element(),
        )
    }

    /// Moves words that have no detail any more to the box at the top.
    fn tell_instead(&mut self, id: &FactId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(typed) = self.drafts.remove(id) else {
            return;
        };
        self.begin_note(window, cx);
        self.note.update(cx, |note, cx| {
            let begun = note.value();
            let words = if begun.trim().is_empty() {
                typed
            } else {
                format!("{begun}\n{typed}")
            };
            note.set_value(words, window, cx);
        });
        self.to_top();
    }

    fn being_put_right(&self, id: &FactId) -> bool {
        self.editing
            .as_ref()
            .is_some_and(|editing| editing.id == *id)
    }

    /// What can be done with the detail, and what stands in the way of sharing.
    fn detail_actions(&self, detail: &MemoryDetail, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let fact = &detail.fact;
        if fact.stopped_at.is_some() {
            return gpui_kit::Empty.into_any_element();
        }
        let busy = self.changes.loading;
        let mut actions = h_flex().w_full().min_w_0().flex_wrap().gap(t.space.small);
        let mut under = None;
        if fact.is_current() {
            let id = fact.id.clone();
            let was = fact.content.clone();
            actions = actions.child(design::in_sight(
                design::resting(
                    design::calm_button("memory-edit", "Correct", cx)
                        .accessibility_label("Correct this detail"),
                    busy,
                    cx,
                )
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.begin_correction(id.clone(), &was, window, cx);
                })),
            ));
            match self.share_target(cx) {
                Ok(with) => {
                    let (button, line) = self.share_actions(detail, &with, cx);
                    actions = actions.children(button);
                    under = line;
                }
                Err(why) => under = Some(Self::cannot_share(&why, cx)),
            }
        }
        let id = fact.id.clone();
        actions = actions.child(design::in_sight(
            design::resting(
                design::calm_button("memory-stop", "Remove", cx)
                    .accessibility_label("Remove this detail"),
                busy,
                cx,
            )
            .on_click(cx.listener(move |view, _, _, cx| {
                view.hush();
                view.removing = Some(id.clone());
                cx.notify();
            })),
        ));
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(actions)
            .children(under)
            .into_any_element()
    }

    // Putting it right.

    fn begin_correction(
        &mut self,
        id: FactId,
        was: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.put_down(cx);
        self.hush();
        self.filling = None;
        let draft = self.drafts.get(&id).cloned();
        let begun_before = draft.is_some();
        let words = draft.unwrap_or_else(|| was.to_owned());
        self.correction.update(cx, |input, cx| {
            input.set_value(words, window, cx);
            input.focus(window, cx);
        });
        self.editing = Some(Editing {
            id,
            was: was.to_owned(),
            begun_before,
        });
        cx.notify();
    }

    pub(super) fn save_correction(&mut self, cx: &mut Context<Self>) {
        let Some(editing) = &self.editing else { return };
        if self.changes.loading {
            return;
        }
        let correction = MemoryCorrection {
            target: editing.id.clone(),
            text: self.correction.read(cx).value().to_string(),
        };
        if correction.text.trim() == editing.was.trim() {
            self.say_wrong(
                Spot::Detail,
                "This is what it says already. Change the words, or press Cancel.",
                cx,
            );
            return;
        }
        match correction.validate() {
            Ok(()) => {
                // Kept until the answer is there, also if another detail is
                // opened in the meantime.
                self.drafts
                    .insert(correction.target.clone(), correction.text.clone());
                self.dropping = false;
                self.change(MemoryAction::Correct(correction), cx);
            }
            Err(_) if correction.text.trim().is_empty() => self.say_wrong(
                Spot::Detail,
                "Write what it should say. If Sovra should stop using this detail, press Cancel and then Remove.",
                cx,
            ),
            Err(_) => self.say_wrong(
                Spot::Detail,
                "That is too long for one detail. Keep it to a few sentences.",
                cx,
            ),
        }
    }

    /// Cancel: at once when nothing was changed, and only after asking when
    /// something was typed.
    fn cancel_correction(&mut self, cx: &mut Context<Self>) {
        let changed = self
            .editing
            .as_ref()
            .is_some_and(|editing| self.unsaved(&editing.id, cx));
        if changed {
            self.dropping = true;
            cx.notify();
        } else {
            self.drop_words(cx);
        }
    }

    fn drop_words(&mut self, cx: &mut Context<Self>) {
        if let Some(editing) = self.editing.take() {
            self.drafts.remove(&editing.id);
        }
        self.filling = None;
        self.dropping = false;
        self.unsay(Spot::Detail, cx);
        cx.notify();
    }

    fn editor(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let saving = self.changes.loading && matches!(self.sent, Some(Sent::Correction(..)));
        let begun_before = self
            .editing
            .as_ref()
            .is_some_and(|editing| editing.begun_before);
        let form = v_flex()
            .id("memory-editor")
            .test_support()
            .role(Role::Group)
            .aria_label("Correct this detail")
            .aria_description(ENTER_SAVES)
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(parts::field(
                "What it should say",
                div()
                    .id("memory-correction-input")
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .child(
                        Textarea::new(&self.correction)
                            .disabled(saving)
                            .aria_label("What it should say"),
                    ),
                cx,
            ))
            .child(parts::caption("memory-correction-keys", ENTER_SAVES, cx))
            .when(begun_before, |form| {
                form.child(parts::caption(
                    "memory-draft",
                    "You began this earlier. It is not saved yet.",
                    cx,
                ))
            });
        if self.dropping {
            return form
                .child(Self::status_line(
                    "memory-drop-question",
                    "Drop the words you typed?",
                    cx,
                ))
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .gap(t.space.small)
                        .child(design::in_sight(
                            design::calm_button("memory-drop-words", "Drop them", cx)
                                .on_click(cx.listener(|view, _, _, cx| view.drop_words(cx))),
                        ))
                        .child(design::in_sight(
                            design::calm_button("memory-keep-words", "Keep writing", cx).on_click(
                                cx.listener(|view, _, window, cx| {
                                    view.dropping = false;
                                    view.correction
                                        .update(cx, |input, cx| input.focus(window, cx));
                                    cx.notify();
                                }),
                            ),
                        )),
                )
                .into_any_element();
        }
        form.child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .gap(t.space.small)
                .child(design::in_sight(
                    design::resting(
                        design::action_button(
                            "memory-save",
                            if saving { "Saving…" } else { "Save" },
                            cx,
                        )
                        .accessibility_label(if saving {
                            "Saving the correction…"
                        } else {
                            "Save the correction"
                        }),
                        self.changes.loading,
                        cx,
                    )
                    .on_click(cx.listener(|view, _, _, cx| view.save_correction(cx))),
                ))
                .child(design::in_sight(
                    design::resting(
                        design::calm_button("memory-cancel-edit", "Cancel", cx),
                        saving,
                        cx,
                    )
                    .on_click(cx.listener(|view, _, _, cx| view.cancel_correction(cx))),
                )),
        )
        .into_any_element()
    }

    // Removing it.

    fn asks_to_remove(&self, id: &FactId, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let id = id.clone();
        let removing = self.changes.loading && matches!(self.sent, Some(Sent::Removal(_)));
        v_flex()
            .id("memory-remove-question")
            .test_support()
            .role(Role::Group)
            .aria_label("Remove this detail?")
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(Self::status_line(
                "memory-remove-what",
                format!(
                    "Remove this detail? Sovra stops using it, its earlier wordings and what they were learned from. The words stay on this computer: “{WITH_HISTORY}” shows them. Your chats stay as they are."
                ),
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
                                "memory-confirm-stop",
                                if removing { "Removing…" } else { "Yes, remove it" },
                                cx,
                            )
                            .text_color(cx.theme().danger),
                            self.changes.loading,
                            cx,
                        )
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.change(MemoryAction::Remove(id.clone()), cx);
                        })),
                    ))
                    .child(design::in_sight(
                        design::resting(
                            design::calm_button("memory-cancel-stop", "Keep it", cx),
                            removing,
                            cx,
                        )
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.removing = None;
                            view.unsay(Spot::Detail, cx);
                            cx.notify();
                        })),
                    )),
            )
            .into_any_element()
    }

    // Where it comes from.

    fn comes_from(&self, detail: &MemoryDetail, cx: &mut Context<Self>) -> AnyElement {
        let mut section = Self::section(
            "memory-comes-from",
            "memory-comes-from-title",
            "Where this comes from",
            cx,
        );
        if let Some(source) = &detail.source {
            let when = self.when(source.occurred_at);
            let origin = match source.kind {
                EpisodeKind::UserMessage => format!("You said this in a chat, {when}:"),
                EpisodeKind::Note => format!("You wrote this yourself, {when}:"),
                EpisodeKind::AgentMessage => format!("A helper said this, not you, {when}:"),
                EpisodeKind::ToolCall => format!("A helper was doing this, {when}:"),
                EpisodeKind::ToolResult => format!("A helper found this, {when}:"),
            };
            let (excerpt, shortened) = exploration::source_excerpt(&source.content);
            let expanded = self.expanded_source.as_ref() == Some(&source.id);
            let shown: SharedString = if expanded {
                SharedString::from(&source.content)
            } else {
                excerpt.into()
            };
            section = section
                .child(parts::caption("memory-source-kind", origin, cx))
                .child(
                    div()
                        .id("memory-source")
                        .test_support()
                        .role(Role::Paragraph)
                        .aria_label(shown.clone())
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Body, cx)
                        .child(design::paragraph(shown)),
                );
            if shortened {
                let source_id = source.id.clone();
                section = section.child(design::in_sight(
                    Self::quiet_press(
                        "memory-expand-source",
                        if expanded {
                            "Show less"
                        } else {
                            "Read all of it"
                        },
                        cx,
                    )
                    .toggled(expanded)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.expanded_source = (!expanded).then(|| source_id.clone());
                        cx.notify();
                    })),
                ));
            }
        } else {
            section = section.child(parts::caption(
                "memory-source-none",
                "The words it came from were not kept with it.",
                cx,
            ));
        }
        let id = detail.fact.id.clone();
        let label = detail.fact.content.clone();
        section
            .child(design::in_sight(
                Self::quiet_press(
                    "memory-supporting-records",
                    "See every record behind it",
                    cx,
                )
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.open_records_behind(id.clone(), label.clone(), window, cx);
                })),
            ))
            .into_any_element()
    }

    fn open_records_behind(
        &mut self,
        id: FactId,
        label: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let from = SupportingDetail {
            id: id.clone(),
            label,
            from_chat: self.from_chat,
            part: self.part,
            trail: self.trail.clone(),
        };
        self.enter_part(Part::Records, window, cx);
        self.supporting = Some(from);
        self.load_sources(
            MemorySourceQuery {
                fact: Some(id),
                ..MemorySourceQuery::default()
            },
            cx,
        );
    }

    /// The detail whose records were read, where it was.
    pub(super) fn back_to_supported(&mut self, cx: &mut Context<Self>) {
        let Some(from) = self.supporting.take() else {
            return;
        };
        self.source_stop = None;
        self.hush();
        self.reading = None;
        self.from_chat = from.from_chat;
        self.part = from.part;
        self.trail = from.trail;
        self.open = Some(from.id.clone());
        if self.covered() {
            self.to_top();
        } else {
            self.return_to_place();
        }
        self.read(MemoryAction::Inspect(from.id), cx);
    }

    /// The wording this one took the place of.
    fn said_before(&self, detail: &MemoryDetail, cx: &mut Context<Self>) -> Option<AnyElement> {
        let previous = detail.fact.replaces.clone()?;
        let before = detail
            .neighborhood
            .connections
            .iter()
            .find(|link| link.fact.id == previous);
        let (words, when): (SharedString, String) = before.map_or_else(
            || ("Open the earlier wording".into(), String::new()),
            |link| {
                (
                    list::one_line(&link.fact.content),
                    self.when(link.fact.created_at),
                )
            },
        );
        let spoken = if when.is_empty() {
            words.to_string()
        } else {
            then(
                &format!("It said before: {words}"),
                &format!("Saved {when}"),
            )
        };
        let line = parts::row(cx).child(design::in_sight(
            parts::short(
                "memory-previous",
                spoken,
                Line {
                    icon: IconName::Clock,
                    state: State::Fine,
                    name: words,
                    detail: when.into(),
                    told: None,
                },
                false,
                cx,
            )
            .on_click(cx.listener(move |view, _, _, cx| view.follow(previous.clone(), cx))),
        ));
        Some(
            Self::section(
                "memory-before",
                "memory-before-title",
                "What it said before",
                cx,
            )
            .child(line)
            .into_any_element(),
        )
    }

    fn names_in(detail: &MemoryDetail, cx: &mut Context<Self>) -> Option<AnyElement> {
        if detail.fact.entities.is_empty() {
            return None;
        }
        Some(
            Self::section(
                "memory-names",
                "memory-names-title",
                "People, places and projects in it",
                cx,
            )
            .child(Self::subject_buttons(
                &detail.fact,
                "memory-detail-subject",
                cx,
            ))
            .into_any_element(),
        )
    }

    /// What few people ask: which AI read it, and how it stands.
    fn more_about(&self, detail: &MemoryDetail, cx: &mut Context<Self>) -> AnyElement {
        const TITLE: &str = "More about where this comes from";
        let t = design::tokens(cx);
        let fact = &detail.fact;
        let read = match &fact.extraction {
            Some(extraction) => format!(
                "{} read the message and worded this detail. It can have misunderstood it.",
                extraction.model
            ),
            None => "No AI worded this detail. It is as it was written.".into(),
        };
        let state = if fact.stopped_at.is_some() {
            "State: removed, kept to look back at."
        } else if !fact.is_current() {
            "State: an earlier version."
        } else if fact.replaces.is_some() {
            "State: the version in use. There are earlier ones."
        } else {
            "State: the version in use. It is the first."
        };
        self.fold("memory-more-about", TITLE, cx)
            .when(self.more_open, |fold| {
                fold.child(
                    crate::knowledge_view::parts::inside("memory-more-inside", TITLE, cx)
                        .gap(t.space.small)
                        .child(parts::caption("memory-read-by", read, cx))
                        .child(parts::caption("memory-version", state, cx)),
                )
            })
            .into_any_element()
    }

    /// The line that folds away what few people ask. There is one on a page.
    pub(super) fn fold(
        &self,
        id: &'static str,
        title: &'static str,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        v_flex().w_full().min_w_0().child(design::in_sight(
            crate::knowledge_view::parts::fold(id, title, None, self.more_open, cx).on_click(
                cx.listener(|view, _, _, cx| {
                    view.more_open = !view.more_open;
                    cx.notify();
                }),
            ),
        ))
    }

    // Sharing it.

    /// The group this detail can go to, when the person may share there.
    fn share_target(&self, cx: &Context<Self>) -> Result<ShareWith, NoShare> {
        let groups = &self.models.read(cx).groups;
        let Some(group) = groups.group.as_ref() else {
            return Err(NoShare::NoGroup);
        };
        let may = groups
            .my_role()
            .is_some_and(sovra_core::group::Role::writes);
        let your_name = groups
            .this_computer
            .and_then(|me| group.owner_of(&me))
            .map(|member| member.name.clone());
        match your_name {
            Some(your_name) if may => Ok(ShareWith {
                group: group.name.clone(),
                only: groups.memberships.len() == 1,
                your_name,
            }),
            Some(_) | None => Err(NoShare::OnlyReads(group.name.clone())),
        }
    }

    fn cannot_share(why: &NoShare, cx: &mut Context<Self>) -> AnyElement {
        match why {
            NoShare::NoGroup => parts::quiet(
                "memory-share-none",
                "To share a detail with family or a team, start or join a group first.",
                Some(
                    design::in_sight(
                        Self::quiet_press("memory-open-groups", "Open Groups", cx).on_click(
                            cx.listener(|view, _, _, cx| {
                                view.models
                                    .update(cx, |_, cx| cx.emit(crate::models_view::OpenGroups));
                            }),
                        ),
                    )
                    .into_any_element(),
                ),
                cx,
            ),
            NoShare::OnlyReads(group) => parts::quiet(
                "memory-share-none",
                format!("In {group} you can read what others share, but not add to it."),
                None,
                cx,
            ),
        }
    }

    /// The press that shares, unless it is shared already, and the line under
    /// it: that it is, or the way to choose whom.
    fn share_actions(
        &self,
        detail: &MemoryDetail,
        with: &ShareWith,
        cx: &mut Context<Self>,
    ) -> (Option<AnyElement>, Option<AnyElement>) {
        let groups = &self.models.read(cx).groups;
        let me = groups.this_computer;
        let worded = sovra_core::group::shareable_text(&detail.fact.content, &with.your_name);
        let already = groups
            .knowledge
            .iter()
            .any(|shared| shared.usable() && Some(shared.author) == me && shared.text == worded);
        if already {
            return (
                None,
                Some(parts::quiet(
                    "memory-shared-already",
                    format!("Shared with {}.", with.group),
                    None,
                    cx,
                )),
            );
        }
        let id = detail.fact.id.clone();
        let words = self
            .share_words
            .get(&id)
            .cloned()
            .unwrap_or_else(|| worded.clone());
        let topics = sovra_core::group::shareable_topics(&detail.fact.entities, &with.your_name);
        let choose = move |view: &mut Self, cx: &mut Context<Self>| {
            let item = crate::group_share_sheet::ShareItem::Note {
                label: "detail".into(),
                text: worded.clone(),
                about: topics.clone(),
            };
            view.models.update(cx, |_, cx| {
                cx.emit(crate::models_view::OpenShareSheet(item));
            });
        };
        // The group on screen is only the one that was looked at last.
        if !with.only {
            let share = design::resting(
                design::calm_button("memory-share", "Share…", cx)
                    .accessibility_label("Choose a group, circle or person to share with"),
                self.changes.loading,
                cx,
            )
            .on_click(cx.listener(move |view, _, _, cx| choose(view, cx)));
            return (Some(design::in_sight(share).into_any_element()), None);
        }
        let share = design::resting(
            design::calm_button("memory-share", "Share", cx)
                .accessibility_label(format!("Share with {}", with.group)),
            self.changes.loading,
            cx,
        )
        .on_click(cx.listener(move |view, _, window, cx| {
            view.put_down(cx);
            view.hush();
            view.share_draft.update(cx, |input, cx| {
                input.set_value(words.clone(), window, cx);
            });
            view.sharing = Some(id.clone());
            // Each share starts with everyone; "Just Sam" is chosen afresh.
            view.share_to = None;
            cx.notify();
        }));
        let choose = Self::quiet_press("memory-share-sheet", "Share it somewhere else", cx)
            .accessibility_label("Choose a group, circle or person to share with")
            .on_click(cx.listener(move |view, _, _, cx| choose(view, cx)));
        (
            Some(design::in_sight(share).into_any_element()),
            Some(h_flex().child(design::in_sight(choose)).into_any_element()),
        )
    }

    /// Rewords the detail for others, then sends it.
    fn share_form(&self, detail: &MemoryDetail, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let Ok(with) = self.share_target(cx) else {
            return self.detail_actions(detail, cx);
        };
        let group = with.group;
        let topics = sovra_core::group::shareable_topics(&detail.fact.entities, &with.your_name);
        let others = self.models.read(cx).groups.others();
        // Someone who has left the group is no longer a choice: the share goes
        // to whoever the page says it goes to.
        let chosen = self
            .share_to
            .filter(|person| others.iter().any(|(other, _)| other == person));
        let chosen_name = chosen.and_then(|person| {
            others
                .iter()
                .find(|(other, _)| *other == person)
                .map(|(_, name)| name.clone())
        });
        let who_sees = match &chosen_name {
            Some(name) => format!(
                "Only you and {name} will see this, and {name}’s helpers can use it. Check that the words make sense to them."
            ),
            None => format!(
                "Everyone in {group} will see this, and their helpers can use it. Check that the words make sense to them."
            ),
        };
        let goes_to = chosen_name.map_or_else(|| group.clone(), |name| format!("just {name}"));
        let waits = self.share_waits();
        let sharing = waits
            && self
                .share_sent
                .as_ref()
                .is_some_and(|sent| sent.id == detail.fact.id);
        let choice = |button: Button, on: bool| {
            design::in_sight(button.selected(on).toggled(on).disabled(sharing)).into_any_element()
        };
        let mut audience = h_flex()
            .id("memory-share-to")
            .test_support()
            .role(Role::Group)
            .aria_label("Who to share it with")
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap(t.space.small)
            .child(choice(
                design::calm_button("memory-share-everyone", format!("Everyone in {group}"), cx)
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.share_to = None;
                        cx.notify();
                    })),
                chosen.is_none(),
            ));
        for (index, (person, name)) in others.into_iter().enumerate() {
            audience = audience.child(choice(
                design::calm_button(("memory-share-just", index), format!("Just {name}"), cx)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.share_to = Some(person);
                        cx.notify();
                    })),
                chosen == Some(person),
            ));
        }
        v_flex()
            .id("memory-share-group")
            .test_support()
            .role(Role::Group)
            .aria_label("Share this detail")
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(audience)
            .child(parts::caption("memory-share-who", who_sees, cx))
            .child(parts::field(
                "The words to share",
                div()
                    .id("memory-share-input")
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .child(
                        Textarea::new(&self.share_draft)
                            .disabled(sharing)
                            .aria_label("Words to share with your group"),
                    ),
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
                            design::action_button(
                                "memory-share-confirm",
                                if sharing { "Sharing…" } else { "Share" },
                                cx,
                            )
                            .accessibility_label(if sharing {
                                format!("Sharing with {goes_to}…")
                            } else {
                                format!("Share with {goes_to}")
                            }),
                            waits,
                            cx,
                        )
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.share(&topics, chosen, &goes_to, cx);
                        })),
                    ))
                    .child(design::in_sight(
                        design::resting(
                            design::calm_button("memory-share-cancel", "Cancel", cx),
                            sharing,
                            cx,
                        )
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.put_down(cx);
                            view.unsay(Spot::Detail, cx);
                            cx.notify();
                        })),
                    )),
            )
            .into_any_element()
    }

    fn share(
        &mut self,
        topics: &[String],
        with: Option<sovra_core::group::PersonId>,
        goes_to: &str,
        cx: &mut Context<Self>,
    ) {
        if self.share_waits() {
            return;
        }
        let text = self.share_draft.read(cx).value().trim().to_owned();
        if let Err(error) = sovra_core::group::check_share(&text, topics) {
            self.say_wrong(
                Spot::Detail,
                format!(
                    "That cannot be shared. {}",
                    plain_reason(&error.to_string())
                ),
                cx,
            );
            return;
        }
        let Some(on_its_way) = self.on_its_way(&text, goes_to, cx) else {
            return;
        };
        let share = GroupCommand::Share {
            text,
            about: topics.to_vec(),
            with,
        };
        let sent = (cx.global::<RuntimeClient>().0).send(Command::Group(GroupCommand::In {
            group: on_its_way.group,
            command: Box::new(share),
        }));
        match sent {
            Ok(()) => {
                self.unsay(Spot::Detail, cx);
                self.share_sent = Some(on_its_way);
                cx.notify();
            }
            // Nothing left this computer: the words stay, to try again.
            Err(error) => self.say_wrong(
                Spot::Detail,
                format!("That was not shared. {error}. Your words are still here."),
                cx,
            ),
        }
    }

    /// Whether what was shared last is not answered yet.
    fn share_waits(&self) -> bool {
        self.share_sent
            .as_ref()
            .is_some_and(|sent| sent.wait.is_some())
    }

    /// What is known before the words leave, to tell the answer from it.
    fn on_its_way(&self, text: &str, goes_to: &str, cx: &mut Context<Self>) -> Option<ShareSent> {
        let id = self.sharing.clone()?;
        // The same refusal can come twice. It is only seen to be a new one when
        // the one that the last try ended with is out of the way.
        let said = self.share_sent.as_ref().and_then(|sent| sent.known.clone());
        self.models.update(cx, |models, _| {
            models
                .groups
                .problem
                .take_if(|now| said.as_ref() == Some(&*now));
        });
        let groups = &self.models.read(cx).groups;
        let group = groups.group.as_ref()?.group;
        let me = groups.this_computer;
        Some(ShareSent {
            id,
            text: text.to_owned(),
            goes_to: goes_to.to_owned(),
            group,
            before: groups
                .knowledge
                .iter()
                .filter(|shared| Some(shared.author) == me)
                .map(|shared| shared.id)
                .collect(),
            known: groups.problem.clone(),
            wait: Some(cx.spawn(async move |view, cx| {
                cx.background_executor().timer(SHARE_WAIT).await;
                let _ = view.update(cx, Self::share_unanswered);
            })),
        })
    }

    /// Something changed in Groups: it can be the answer to what was shared.
    pub(super) fn follow_share(&mut self, cx: &mut Context<Self>) {
        let Some(sent) = &self.share_sent else { return };
        let groups = &self.models.read(cx).groups;
        let me = groups.this_computer;
        let there = groups
            .group
            .as_ref()
            .is_some_and(|group| group.group == sent.group)
            && groups.knowledge.iter().any(|shared| {
                Some(shared.author) == me
                    && !sent.before.contains(&shared.id)
                    && shared.text.trim() == sent.text
            });
        if there {
            self.share_arrived(cx);
            return;
        }
        let refusal = groups
            .problem
            .clone()
            .filter(|problem| sent.wait.is_some() && sent.known.as_ref() != Some(problem));
        if let Some(problem) = refusal {
            let reason = plain_reason(problem.message());
            self.share_stopped(
                Some(problem),
                format!("That was not shared. {reason} Your words are kept."),
                cx,
            );
        }
    }

    fn share_arrived(&mut self, cx: &mut Context<Self>) {
        let Some(sent) = self.share_sent.take() else {
            return;
        };
        let in_form = self.sharing.as_ref() == Some(&sent.id);
        let typed = if in_form {
            Some(self.share_draft.read(cx).value().to_string())
        } else {
            self.share_words.get(&sent.id).cloned()
        };
        // Words that were changed since then are still to be shared.
        if typed.is_some_and(|typed| typed.trim() == sent.text) {
            self.share_words.remove(&sent.id);
            if in_form {
                self.sharing = None;
            }
        }
        self.say(
            self.share_spot(&sent.id),
            format!(
                "Shared with {}. Their computers get it as soon as they are connected.",
                sent.goes_to
            ),
        );
        cx.notify();
    }

    fn share_unanswered(&mut self, cx: &mut Context<Self>) {
        let Some(sent) = &self.share_sent else { return };
        let words = format!(
            "It is not known yet whether this was shared with {}. Look in Groups before you share it again. Your words are kept.",
            sent.goes_to
        );
        let known = sent.known.clone();
        self.share_stopped(known, words, cx);
    }

    /// It can be tried again.
    fn share_stopped(
        &mut self,
        known: Option<sovra_core::group::GroupProblem>,
        words: String,
        cx: &mut Context<Self>,
    ) {
        let Some(sent) = &mut self.share_sent else {
            return;
        };
        sent.wait = None;
        sent.known = known;
        let id = sent.id.clone();
        self.say_wrong(self.share_spot(&id), words, cx);
    }

    /// Said at the detail as long as it is open, and at the list after that.
    fn share_spot(&self, id: &FactId) -> Spot {
        if self.open.as_ref() == Some(id) {
            Spot::Detail
        } else {
            Spot::List
        }
    }

    // What it goes together with.

    /// The names in a detail. Each shows what else mentions it.
    pub(super) fn subject_buttons(
        fact: &sovra_core::Fact,
        prefix: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap(t.space.small)
            .children(
                fact.entities
                    .iter()
                    .take(16)
                    .enumerate()
                    .map(|(index, subject)| {
                        let name = subject.clone();
                        let shown = list::said_name(subject);
                        let label = if shown == "you" {
                            "You".to_owned()
                        } else {
                            shown.clone()
                        };
                        design::in_sight(
                            design::calm_button((prefix, index), label, cx)
                                .max_w_full()
                                .accessibility_label(format!("Show what mentions {shown}"))
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.show_about(name.clone(), window, cx);
                                })),
                        )
                    }),
            )
    }

    fn connected_details(
        &self,
        detail: &MemoryDetail,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let section = Self::section(
            "memory-connections",
            "memory-connections-title",
            "Connected details",
            cx,
        );
        // The wording before this one has a part of its own.
        let links: Vec<_> = detail
            .neighborhood
            .connections
            .iter()
            .filter(|link| detail.fact.replaces.as_ref() != Some(&link.fact.id))
            .enumerate()
            .collect();
        if links.is_empty() {
            return section.child(parts::caption(
                "memory-connections-empty",
                "None yet. Details that mention the same people, places and projects come together here.",
                cx,
            ));
        }
        let more = detail.neighborhood.has_more;
        section
            .child(parts::caption(
                "memory-connections-what",
                "They come from the same message, or mention the same name. That alone does not mean that they belong together.",
                cx,
            ))
            .children(links.into_iter().map(|(index, link)| {
                let id = link.fact.id.clone();
                let when = self.when(link.fact.created_at);
                let mut about = format!("{} · {when}", reason_words(&link.reason));
                if link.fact.stopped_at.is_some() {
                    about.push_str(" · Removed");
                } else if !link.fact.is_current() {
                    about.push_str(" · Corrected since");
                }
                parts::row(cx).child(design::in_sight(
                    parts::line(
                        ("memory-connection-open", index),
                        format!("{}. {about}", link.fact.content),
                        Line {
                            icon: IconName::Link,
                            state: State::Fine,
                            name: list::one_line(&link.fact.content),
                            detail: about.clone().into(),
                            told: Some(parts::Told {
                                id: ("memory-connection-reason", index).into(),
                                role: Role::Note,
                                words: about.into(),
                            }),
                        },
                        false,
                        cx,
                    )
                    .on_click(cx.listener(move |view, _, _, cx| view.follow(id.clone(), cx))),
                ))
            }))
            .when(more, |section| {
                section.child(parts::caption(
                    "memory-connections-more",
                    "There are more. Press a name above to see everything that mentions it.",
                    cx,
                ))
            })
    }
}

fn reason_words(reason: &MemoryConnectionReason) -> String {
    match reason {
        MemoryConnectionReason::PreviousVersion => "What it said before".into(),
        MemoryConnectionReason::NewerVersion => "What it says now".into(),
        MemoryConnectionReason::SameSource => "From the same message".into(),
        MemoryConnectionReason::SharedSubjects(names) => format!(
            "Also mentions {}",
            names
                .iter()
                .map(|name| list::said_name(name))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}
