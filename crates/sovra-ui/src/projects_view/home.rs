//! A project's page: a few of everything in it, always in the same order, each
//! with what leads to all of it. A part with nothing in it keeps its place as
//! one quiet line, so that the page does not move when the first thing comes.
use super::board::Place;
use super::parts::{self, Line, State, Told};
use super::*;
use gpui_kit::component::{button::Button, checkbox::Checkbox};
use gpui_kit::relative;
use sovra_core::projects::{BoardCard, BoardColumn, ProjectBoard};

/// How many things a part shows of its own.
const SHOWN: usize = 3;

/// Something that was begun and not saved, and the press that goes on with it.
pub(super) fn draft_line(id: &'static str, name: String, cx: &App) -> Button {
    parts::line(
        id,
        format!("Go on with {name}. It is not saved yet"),
        Line {
            icon: IconName::Pencil,
            state: State::Unsaved,
            name: name.into(),
            detail: "Not saved yet".into(),
            told: None,
        },
        false,
        cx,
    )
}

impl ProjectsView {
    pub(super) fn home(
        &self,
        shown: &Shown,
        project: &Project,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let chats = Self::chats_part(shown, project, cx);
        let files = self.files_part(shown, project, cx);
        let tasks = self.tasks_part(project, cx);
        let meetings = self.meetings_part(project, cx);
        let artifacts = self.artifacts_part(shown, project, cx);
        let code = (!project.code_projects.is_empty()).then(|| Self::linked_code(project, cx));
        // Side by side where the page is wide enough for both, and otherwise one
        // after the other in the same order.
        let side = || {
            v_flex()
                .prefer_width(t.layout.inspector_width)
                .gap(t.space.large)
        };
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.large)
            .children(Self::newer(shown, project, cx))
            .children(self.instructions_part(project, cx))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_start()
                    .gap(t.space.large)
                    .child(side().child(chats).child(files))
                    .child(
                        side()
                            .child(tasks)
                            .child(meetings)
                            .child(artifacts)
                            .children(code),
                    ),
            )
            .into_any_element()
    }

    /// Someone in the group shared a newer version of this project.
    fn newer(shown: &Shown, project: &Project, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = design::tokens(cx);
        let (group, offer) = shown
            .offers
            .iter()
            .find(|(_, offer)| offer.joined.as_ref() == Some(&project.id) && offer.newer)?;
        let offer = offer.clone();
        let words = format!("{} shared a newer version in {}.", offer.by, group);
        Some(
            h_flex()
                .id("project-newer")
                .test_support()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap(t.space.small)
                .p(t.space.small)
                .rounded(t.radius.card)
                .bg(t.board.accent_soft)
                .child(
                    div()
                        .id("project-newer-text")
                        .test_support()
                        .role(Role::Note)
                        .aria_label(words.clone())
                        .prefer_width(t.layout.card_min_width)
                        .sovra_text(TextRole::Detail, cx)
                        .child(design::paragraph(words)),
                )
                .child(design::in_sight(
                    design::calm_button("project-get-newer", "Get it", cx)
                        .on_click(cx.listener(move |view, _, _, cx| view.join(&offer, cx))),
                ))
                .into_any_element(),
        )
    }

    /// What every chat here knows, or the way back to changing it.
    fn instructions_part(&self, project: &Project, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.about_unsaved(&project.id, cx) {
            let about = project.about.clone();
            return Some(
                parts::row(cx)
                    .child(design::in_sight(
                        draft_line("project-about-draft", "Instructions".to_owned(), cx).on_click(
                            cx.listener(move |view, _, window, cx| {
                                view.write_about(about.clone(), window, cx);
                            }),
                        ),
                    ))
                    .into_any_element(),
            );
        }
        (!project.about.is_empty()).then(|| Self::instructions_line(project, cx))
    }

    fn instructions_line(project: &Project, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let words = format!("Every chat here knows: {}", project.about);
        let about = project.about.clone();
        h_flex()
            .w_full()
            .min_w_0()
            .items_start()
            .gap(t.space.small)
            .px(t.space.small)
            .child(
                div()
                    .id("project-about-shown")
                    .test_support()
                    .role(Role::Note)
                    .aria_label(words.clone())
                    .flex_1()
                    .min_w_0()
                    .whitespace_normal()
                    .line_clamp(2)
                    .sovra_text(TextRole::Detail, cx)
                    .text_color(t.text_secondary)
                    .child(words),
            )
            .child(design::in_sight(
                design::text_button("project-about-edit", "Edit", cx)
                    .flex_shrink_0()
                    .accessibility_label("Edit the instructions for this project")
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.write_about(about.clone(), window, cx);
                    })),
            ))
            .into_any_element()
    }

    fn chats_part(shown: &Shown, project: &Project, cx: &mut Context<Self>) -> AnyElement {
        let mut chats = shown.chats_of(project);
        // Newest first already; what is pinned comes before that.
        chats.sort_by_key(|row| !row.pinned);
        let now = wall_time();
        let more = (!chats.is_empty()).then(|| {
            design::in_sight(
                parts::see_all(
                    "project-history",
                    shown.all_chats_here.then_some(chats.len()),
                    "chats",
                    cx,
                )
                .on_click(cx.listener(|view, _, _, cx| view.go(Panel::Conversations, cx))),
            )
            .into_any_element()
        });
        let none = chats.is_empty().then(|| {
            parts::quiet(
                "project-no-chats",
                "What you say in a chat here stays in this project.",
                Some(
                    design::in_sight(
                        design::text_button("project-first-chat", "New chat", cx).on_click(
                            cx.listener(|view, _, window, cx| {
                                view.start_chat(window, cx);
                            }),
                        ),
                    )
                    .into_any_element(),
                ),
                cx,
            )
        });
        let rows: Vec<_> = chats
            .into_iter()
            .take(SHOWN)
            .enumerate()
            .map(|(index, chat)| Self::chat_line(index, chat, now, cx))
            .map(|line| parts::row(cx).child(line))
            .collect();
        parts::part(
            "project-part-chats",
            "project-chats-title",
            "Chats",
            more,
            cx,
        )
        .children(none)
        .children(rows)
        .into_any_element()
    }

    /// The press that opens a chat, on the page and in the list of them all.
    pub(super) fn chat_line(
        index: usize,
        chat: &ChatRow,
        now: Timestamp,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let id = chat.id.clone();
        let when = if chat.current {
            "Open now".to_owned()
        } else {
            format_relative_time(chat.updated_at, now)
        };
        let detail = if chat.pinned {
            format!("Pinned · {when}")
        } else {
            when
        };
        design::in_sight(
            parts::line(
                ("project-chat", index),
                format!("Open {} · {detail}", chat.title),
                Line {
                    icon: IconName::MessageCircle,
                    state: State::Fine,
                    name: chat.title.clone().into(),
                    detail: detail.into(),
                    told: None,
                },
                chat.current,
                cx,
            )
            .on_click(cx.listener(move |view, _, _, cx| {
                let _ = view
                    .shell
                    .update(cx, |shell, cx| shell.select_thread(&id, cx));
            })),
        )
    }

    fn files_part(&self, shown: &Shown, project: &Project, cx: &mut Context<Self>) -> AnyElement {
        let count = project.sources.len();
        let draft = self.note_draft(&project.id, cx).map(|name| {
            parts::row(cx).child(design::in_sight(
                draft_line("project-note-draft", name, cx)
                    .on_click(cx.listener(|view, _, window, cx| view.write_note(window, cx))),
            ))
        });
        let none = (count == 0 && draft.is_none()).then(|| {
            let add = design::in_sight(
                design::text_button("project-first-file", "Add files", cx)
                    .on_click(cx.listener(|view, _, window, cx| view.choose(false, window, cx))),
            );
            parts::quiet(
                "project-empty",
                "Drag files here and every chat in this project can use them.",
                Some(add.into_any_element()),
                cx,
            )
        });
        let more = (count > 0).then(|| {
            design::in_sight(
                parts::see_all("project-context", Some(count), "files and notes", cx)
                    .on_click(cx.listener(|view, _, _, cx| view.go(Panel::Sources, cx))),
            )
            .into_any_element()
        });
        // What needs the person comes first, and then what was added last.
        let mut order: Vec<_> = project
            .sources
            .iter()
            .enumerate()
            .map(|(index, source)| {
                (
                    index,
                    source,
                    SourceState::of(source, project, &shown.reading),
                )
            })
            .collect();
        order.sort_by_key(|(index, _, state)| (!state.failed(), std::cmp::Reverse(*index)));
        let rows: Vec<_> = order
            .into_iter()
            .take(SHOWN)
            .map(|(index, source, state)| {
                let row = parts::row(cx).child(design::in_sight(Self::source_line(
                    project, source, index, state, cx,
                )));
                if state.retry {
                    row.child(design::in_sight(Self::refresh_button(
                        project, source, index, state, cx,
                    )))
                } else {
                    row
                }
            })
            .collect();
        parts::part(
            "project-part-files",
            "project-sources-title",
            "Files and notes",
            more,
            cx,
        )
        .children(none)
        .children(draft)
        .children(rows)
        .into_any_element()
    }

    /// The press that reads one thing. What is switched off is not read, so the
    /// press leads to its switch instead.
    pub(super) fn source_line(
        project: &Project,
        source: &ProjectSource,
        index: usize,
        state: SourceState,
        cx: &Context<Self>,
    ) -> Button {
        let label = source.label();
        let detail = if state.failed() {
            state.words.to_owned()
        } else if state.ready {
            source.kind_label().to_owned()
        } else {
            format!("{} · {}", source.kind_label(), state.words)
        };
        let (id, path, on) = (project.id.clone(), source.path.clone(), source.on);
        parts::line(
            ("project-source-open", index),
            if on {
                format!("Open {label}")
            } else {
                format!("{label} is off. Show its switch")
            },
            Line {
                icon: if state.failed() {
                    IconName::TriangleAlert
                } else {
                    source_icon(source.kind)
                },
                state: if state.failed() {
                    State::Failed
                } else {
                    State::Fine
                },
                name: label.clone().into(),
                detail: detail.into(),
                told: Some(Told {
                    id: ("project-source-status", index).into(),
                    role: Role::Status,
                    words: format!("{label} · {}", state.words).into(),
                }),
            },
            false,
            cx,
        )
        .on_click(cx.listener(move |view, _, _, cx| {
            if !on {
                view.go(Panel::Sources, cx);
                return;
            }
            let Some(scope) = view.shell.upgrade().and_then(|shell| {
                let state = &shell.read(cx).state.projects;
                let project = state.opened().filter(|project| project.id == id)?;
                project
                    .sources
                    .iter()
                    .any(|source| source.path == path && source.on)
                    .then(|| project.file_scope())
            }) else {
                return;
            };
            view.read_source(&id, scope, &path, cx);
        }))
    }

    fn tasks_part(&self, project: &Project, cx: &mut Context<Self>) -> AnyElement {
        let open = project
            .all_cards()
            .filter(|(_, card)| !card.archived && card.column != BoardColumn::Done)
            .count();
        let (words, spoken) = if open == 0 {
            ("Open board".to_owned(), "Open the task board".to_owned())
        } else {
            (
                format!("Open board ({open})"),
                format!("Open the task board. {open} still to do"),
            )
        };
        let board = design::in_sight(
            design::text_button("project-board", words, cx)
                .accessibility_label(spoken)
                .on_click(cx.listener(|view, _, _, cx| view.go(Panel::Board, cx))),
        );
        let mut tasks: Vec<_> = project
            .all_cards()
            .filter(|(_, card)| !card.archived)
            // What was ticked here stays, so that it can be taken back.
            .filter(|(_, card)| card.column != BoardColumn::Done || self.board.ticked(card.id))
            .filter(|(_, card)| !self.board.drafting(&project.id, card.id))
            .collect();
        // What is due first, then what has no date, in the order it was written.
        tasks.sort_by_key(|(_, card)| (card.reminder.is_none(), card.reminder, card.id));
        let draft = self.board.draft_name(&project.id, cx).map(|name| {
            parts::row(cx).child(design::in_sight(
                draft_line("project-task-draft", name, cx)
                    .on_click(cx.listener(|view, _, _, cx| view.go_on_with_task(cx))),
            ))
        });
        let none = (tasks.is_empty() && draft.is_none()).then(|| {
            let add = design::in_sight(
                design::text_button("project-first-task", "Add a task", cx).on_click(cx.listener(
                    |view, _, window, cx| {
                        view.new_task(window, cx);
                    },
                )),
            );
            parts::quiet(
                "project-no-tasks",
                if project.active_card_count() > 0 {
                    "Everything on the board is done."
                } else {
                    "Write down what needs doing, with a reminder if you like."
                },
                Some(add.into_any_element()),
                cx,
            )
        });
        let rows: Vec<_> = tasks
            .into_iter()
            .take(SHOWN)
            .map(|(board, card)| self.task_line(project, board, card, cx))
            .collect();
        parts::part(
            "project-part-tasks",
            "project-tasks-title",
            "Tasks",
            Some(board.into_any_element()),
            cx,
        )
        .children(none)
        .children(draft)
        .children(rows)
        .into_any_element()
    }

    /// One task: a box that ticks it, and its name, which opens it.
    fn task_line(
        &self,
        project: &Project,
        board: &ProjectBoard,
        card: &BoardCard,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let id = card.id;
        let done = card.column == BoardColumn::Done;
        let when = match card.reminder {
            Some(at) => Some(at.short_day(self.clock(cx))),
            None if card.column == BoardColumn::InProgress => Some(card.column.label().to_owned()),
            None => None,
        };
        let on = (project.board_count() > 1).then(|| board.name.clone());
        let end = [when, on]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
        let (at, column) = (Place::of(project, board), card.column);
        let open_project = project.id.clone();
        parts::row(cx)
            .id(("project-task-row", id))
            .test_support()
            .role(Role::Group)
            .aria_label(card.title.clone())
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .justify_center()
                    // The box stands under the middle of the icons above it.
                    .w(t.board.tile)
                    .ml(t.space.small)
                    .child(design::group_in_sight(
                        div().id(("project-task-tick", id)).child(
                            Checkbox::new(("project-task-done", id))
                                .cursor_pointer()
                                .checked(done)
                                .accessibility_label(format!("{} is done", card.title))
                                .on_click(cx.listener(move |view, on: &bool, _, cx| {
                                    view.tick(&at, id, column, *on, cx);
                                })),
                        ),
                    )),
            )
            .child(design::in_sight(
                design::button(("project-task", id), "", cx)
                    .ghost()
                    .flex_1()
                    .min_w_0()
                    .h_auto()
                    .justify_start()
                    .gap(t.space.small)
                    .px(t.space.small)
                    .py(t.space.snug)
                    .accessibility_label(if end.is_empty() {
                        format!("Open the task {}", card.title)
                    } else {
                        format!("Open the task {} · {end}", card.title)
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_left()
                            .sovra_text(TextRole::Body, cx)
                            .when(done, |name| {
                                name.line_through().text_color(t.text_secondary)
                            })
                            .child(card.title.clone()),
                    )
                    .when(!end.is_empty(), |row| {
                        row.child(
                            div()
                                .max_w(relative(0.5))
                                .truncate()
                                .sovra_text(TextRole::Detail, cx)
                                .text_color(t.text_secondary)
                                .child(end),
                        )
                    })
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.open_card(&open_project, id, window, cx);
                    })),
            ))
            .into_any_element()
    }

    fn meetings_part(&self, project: &Project, cx: &mut Context<Self>) -> AnyElement {
        let count = project.meetings.len();
        let zone = self.zone(cx);
        let more = (count > 0).then(|| {
            design::in_sight(
                parts::see_all("project-meetings", Some(count), "meetings", cx)
                    .on_click(cx.listener(|view, _, _, cx| view.list_meetings(cx))),
            )
            .into_any_element()
        });
        let draft = self.meetings.draft_name(&project.id, cx).map(|name| {
            parts::row(cx).child(design::in_sight(
                draft_line("project-meeting-draft", name, cx).on_click(
                    cx.listener(|view, _, _, cx| view.go_on_with_meeting(MeetingFrom::Page, cx)),
                ),
            ))
        });
        let none = (count == 0 && draft.is_none()).then(|| {
            let add = design::in_sight(
                design::text_button("project-first-meeting", "New meeting", cx).on_click(
                    cx.listener(|view, _, window, cx| {
                        view.new_meeting(window, cx);
                    }),
                ),
            );
            parts::quiet(
                "project-no-meetings",
                "Take notes and turn follow-ups into tasks.",
                Some(add.into_any_element()),
                cx,
            )
        });
        let mut meetings: Vec<_> = project
            .meetings
            .iter()
            .filter(|meeting| !self.meetings.drafting(&project.id, &meeting.id))
            .collect();
        meetings.sort_by_key(|meeting| std::cmp::Reverse(meeting.updated_at));
        let rows: Vec<_> = meetings
            .into_iter()
            .take(SHOWN)
            .enumerate()
            .map(|(index, meeting)| {
                let (id, key) = (project.id.clone(), meeting.id.clone());
                parts::row(cx).child(design::in_sight(
                    Self::meeting_line(("project-meeting", index), meeting, &zone, cx).on_click(
                        cx.listener(move |view, _, window, cx| {
                            view.open_library_meeting(MeetingFrom::Page, &id, &key, window, cx);
                        }),
                    ),
                ))
            })
            .collect();
        parts::part(
            "project-part-meetings",
            "meetings-heading",
            "Meetings",
            more,
            cx,
        )
        .children(none)
        .children(draft)
        .children(rows)
        .into_any_element()
    }

    fn artifacts_part(
        &self,
        shown: &Shown,
        project: &Project,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // No number: this list also finds files, notes and meetings.
        let more = design::in_sight(
            parts::see_all("project-saved-tab", None, "artifacts", cx)
                .on_click(cx.listener(|view, _, _, cx| view.go(Panel::Saved, cx))),
        );
        let rows = self.newest_saved(shown, project, SHOWN, cx);
        let none = rows.is_empty().then(|| {
            parts::quiet(
                "project-nothing-saved",
                "Press Save under a reply, or record a meeting, to keep it here.",
                None,
                cx,
            )
        });
        parts::part(
            "project-part-artifacts",
            "project-saved-title",
            "Artifacts",
            Some(more.into_any_element()),
            cx,
        )
        .children(none)
        .children(rows)
        .into_any_element()
    }
}
