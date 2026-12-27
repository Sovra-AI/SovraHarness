//! A board belongs to exactly one project. Every mutation targets the board
//! revision the person saw, including a drag that outlives a chat update.
use std::collections::BTreeMap;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _,
    button::ButtonVariants as _,
    h_flex,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    v_flex,
};
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Role, StatefulInteractiveElement as _, Styled as _, Subscription,
    TestSupportExt as _, Window, div, prelude::FluentBuilder as _,
};
use sovra_core::projects::{
    BoardAction, BoardCard, BoardColumn, Project, ProjectCommand, parse_reminder,
};
use sovra_core::{Command, LocalTime};

use super::{Panel, ProjectsView, caption, fill, section_title};
use crate::RuntimeClient;
use crate::design::{self, FitsPane as _, SovraStyled as _, Surface, TextRole};
use crate::widgets::record_fields::{input, textarea};

#[derive(Default)]
pub(super) struct BoardState {
    drafts: BTreeMap<String, Draft>,
    pub(super) archived: bool,
}

struct Draft {
    original: Option<BoardCard>,
    title: Entity<InputState>,
    details: Entity<TextareaState>,
    reminder: Entity<InputState>,
    saving: Option<Saving>,
    _events: [Subscription; 2],
}

struct Saving {
    revision: u64,
    failures: u64,
    expected: BoardCard,
}

pub(super) fn reminder_text(at: LocalTime) -> String {
    String::from(at).replace('T', " ")
}

impl Draft {
    fn stale(&self, project: &Project) -> bool {
        self.original
            .as_ref()
            .is_some_and(|card| !project.board.cards.contains(card))
    }
}

impl BoardState {
    pub(super) fn editing(&self, id: &str) -> bool {
        self.drafts.contains_key(id)
    }

    /// Keep an unacknowledged draft through navigation, failed saves and
    /// unrelated updates. Only the expected result can clear it.
    pub(super) fn sync(&mut self, project: Option<&Project>, failures: u64) {
        let Some(project) = project else { return };
        if !project.board.cards.iter().any(|card| card.archived) {
            self.archived = false;
        }
        let Some(draft) = self.drafts.get_mut(&project.id) else {
            return;
        };
        if let Some(pending) = &draft.saving {
            if project.board.revision > pending.revision
                && project.board.cards.contains(&pending.expected)
            {
                self.drafts.remove(&project.id);
            } else if failures > pending.failures || project.board.revision > pending.revision {
                draft.saving = None;
            }
        }
    }
}

#[derive(Clone)]
struct DragCard {
    project: String,
    revision: u64,
    id: u64,
    title: String,
}

impl Render for DragCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = design::tokens(cx);
        div()
            .max_w(t.layout.card_min_width)
            .p(t.space.small)
            .sovra_surface(Surface::Elevated, cx)
            .child(design::paragraph(self.title.clone()))
    }
}

impl ProjectsView {
    pub(super) fn board_button(
        &self,
        project: &Project,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let active = project.board.cards.iter().filter(|c| !c.archived).count();
        let label = if active == 0 {
            "Board".to_owned()
        } else {
            format!("Board ({active})")
        };
        design::button("project-board", label, cx)
            .small()
            .ghost()
            .icon(IconName::LayoutGrid)
            .tooltip("Keep track of this project’s tasks")
            .selected(self.panel == Panel::Board)
            .toggled(self.panel == Panel::Board)
            .on_click(cx.listener(|view, _, _, cx| view.toggle(Panel::Board, cx)))
    }

    pub(super) fn write_card(
        &mut self,
        id: &str,
        original: Option<BoardCard>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.open_id(cx).as_deref() != Some(id) || self.board.drafts.contains_key(id) {
            return;
        }
        let title = input("", window, cx);
        let details = textarea(
            original.as_ref().map_or("", |card| &card.details),
            window,
            cx,
        );
        let reminder = cx.new(|cx| InputState::new(window, cx).placeholder("Tomorrow at 9am"));
        if let Some(at) = original.as_ref().and_then(|card| card.reminder) {
            reminder.update(cx, |state, cx| fill(state, reminder_text(at), window, cx));
        }
        title.update(cx, |state, cx| {
            if let Some(card) = &original {
                fill(state, card.title.clone(), window, cx);
            }
            state.focus(window, cx);
        });
        let project = id.to_owned();
        let listen = move |view: &mut Self,
                           _: &Entity<InputState>,
                           event: &InputEvent,
                           _: &mut Window,
                           cx: &mut Context<Self>| match event {
            InputEvent::PressEnter { .. } if view.panel == Panel::Board => {
                view.save_card(&project, false, cx);
            }
            InputEvent::Change => cx.notify(),
            _ => {}
        };
        let events = [
            cx.subscribe_in(&title, window, listen.clone()),
            cx.subscribe_in(&reminder, window, listen),
        ];
        self.board.drafts.insert(
            id.to_owned(),
            Draft {
                original,
                title,
                details,
                reminder,
                saving: None,
                _events: events,
            },
        );
        self.scroll.set_offset(gpui_kit::Point::default());
        cx.notify();
    }

    fn save_card(&mut self, id: &str, save_as_new: bool, cx: &mut Context<Self>) {
        let Some(draft) = self
            .board
            .drafts
            .get(id)
            .filter(|draft| draft.saving.is_none())
        else {
            return;
        };
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let Some(project) = shell
            .read(cx)
            .state
            .projects
            .opened()
            .filter(|p| p.id == id)
        else {
            return;
        };
        if draft.stale(project) && !save_as_new {
            self.say(
                "The card changed. Press Save as new card to keep both versions.".into(),
                cx,
            );
            return;
        }
        let title = draft.title.read(cx).value().to_string();
        let details = draft.details.read(cx).value().to_string();
        let original = draft.original.as_ref().filter(|_| !save_as_new);
        let existing = original.and_then(|card| card.reminder);
        let typed = draft.reminder.read(cx).value();
        let action = if typed.trim() != existing.map(reminder_text).unwrap_or_default() {
            let state = &shell.read(cx).state;
            let reminder = if typed.trim().is_empty() {
                None
            } else {
                match parse_reminder(typed.trim(), state.now(), &state.local_zone_or_utc()) {
                    Ok(at) => Some(at),
                    Err(problem) => {
                        self.scroll.set_offset(gpui_kit::Point::default());
                        self.say(problem.0, cx);
                        return;
                    }
                }
            };
            BoardAction::SetTask {
                id: original.map(|card| card.id),
                title,
                details,
                column: original.map_or(BoardColumn::ToDo, |card| card.column),
                reminder,
            }
        } else if let Some(card) = original {
            BoardAction::Edit {
                id: card.id,
                title,
                details,
            }
        } else {
            BoardAction::Add {
                title,
                details,
                column: BoardColumn::ToDo,
            }
        };
        let expected = match project.board.preview(&action) {
            Ok(card) => card,
            Err(message) => {
                self.say(message.0, cx);
                return;
            }
        };
        if draft.original.as_ref() == Some(&expected) && !draft.stale(project) {
            self.board.drafts.remove(id);
            cx.notify();
            return;
        }
        let revision = project.board.revision;
        let failures = shell.read(cx).state.projects.failed_updates;
        if self.change_card(id, revision, action, cx)
            && let Some(draft) = self.board.drafts.get_mut(id)
        {
            draft.saving = Some(Saving {
                revision,
                failures,
                expected,
            });
        }
    }

    fn change_card(
        &mut self,
        id: &str,
        revision: u64,
        action: BoardAction,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.open_id(cx).as_deref() != Some(id) || self.panel != Panel::Board {
            return false;
        }
        let command = ProjectCommand::Board {
            id: id.to_owned(),
            revision,
            action,
        };
        if cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Projects(command))
            .is_err()
        {
            self.say("Couldn’t update the board. Try again.".into(), cx);
            return false;
        }
        cx.notify();
        true
    }

    fn card_editor(project: &Project, draft: &Draft, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let save_id = project.id.clone();
        let cancel_id = save_id.clone();
        let saving = draft.saving.is_some();
        let stale = draft.stale(project);
        let save = if saving {
            "Saving…"
        } else if stale {
            "Save as new card"
        } else {
            "Save card"
        };
        let conflict = "This card changed while you were writing. Save your version as a new card or cancel to keep the other version.";
        v_flex()
            .id("board-editor")
            .test_support()
            .w_full()
            .min_w_0()
            .max_w(t.layout.reading_width)
            .sovra_surface(Surface::Matte, cx)
            .gap(t.space.small)
            .p(t.space.medium)
            .when(stale, |form| {
                form.child(caption("board-conflict", conflict, cx))
            })
            .child("Card title")
            .child(
                Input::new(&draft.title)
                    .id("board-title")
                    .aria_label("Card title")
                    .disabled(saving),
            )
            .child("Details (optional)")
            .child(
                div().id("board-details").test_support().w_full().child(
                    Textarea::new(&draft.details)
                        .aria_label("Card details")
                        .disabled(saving),
                ),
            )
            .child("Remind me (optional)")
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.small)
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&draft.reminder)
                                .id("board-reminder")
                                .aria_label("Reminder date and time")
                                .disabled(saving),
                        ),
                    )
                    .when(!draft.reminder.read(cx).value().is_empty(), |row| {
                        let reminder = draft.reminder.clone();
                        row.child(
                            design::button("board-reminder-clear", "Clear", cx)
                                .accessibility_label("Clear reminder")
                                .small()
                                .ghost()
                                .disabled(saving)
                                .on_click(cx.listener(move |_, _, window, cx| {
                                    reminder.update(cx, |input, cx| {
                                        input.set_value("", window, cx);
                                        input.focus(window, cx);
                                    });
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .child(caption(
                "board-reminder-help",
                "Try “tomorrow at 9am” or a date and time like “2030-05-14 09:00”.",
                cx,
            ))
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        design::primary_button("board-save", save, cx)
                            .disabled(saving || draft.title.read(cx).value().trim().is_empty())
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.save_card(&save_id, stale, cx);
                            })),
                    )
                    .child(
                        design::button("board-cancel", "Cancel", cx)
                            .disabled(saving)
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.board.drafts.remove(&cancel_id);
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn board_panel(&self, project: &Project, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let draft = self.board.drafts.get(&project.id);
        let archived = project.board.cards.iter().filter(|c| c.archived).count();
        let id = project.id.clone();
        let mut board = v_flex()
            .id("project-board-panel")
            .test_support()
            .role(Role::Group)
            .aria_label(format!("Task board for {}", project.name))
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(section_title("board-heading", "Task board", cx))
                    .when(draft.is_none(), |bar| {
                        bar.child(
                            design::primary_button("board-add", "Add card", cx)
                                .icon(IconName::Plus)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.write_card(&id, None, window, cx);
                                })),
                        )
                        .when(archived > 0, |bar| {
                            bar.child(
                                design::button(
                                    "board-archived",
                                    format!("Archived ({archived})"),
                                    cx,
                                )
                                .selected(self.board.archived)
                                .toggled(self.board.archived)
                                .on_click(cx.listener(
                                    |view, _, _, cx| {
                                        view.board.archived = !view.board.archived;
                                        cx.notify();
                                    },
                                )),
                            )
                        })
                    }),
            );
        if let Some(draft) = draft {
            board = board.child(Self::card_editor(project, draft, cx));
        } else {
            let hint = project.board.cards.iter().find(|card| !card.archived).map_or_else(
                || "Choose Add card or type “Add todo to pick tiles tomorrow at 9am” in chat.".to_owned(),
                |card| {
                    let target = if card.column == BoardColumn::Done { "To do" } else { "Done" };
                    format!("Drag a card by its title or choose where to move it. In chat, try “Move card #{} to {target}”.",card.id)
                });
            board = board.child(caption("board-help", hint, cx));
        }
        let editing = draft.is_some();
        if self.board.archived && !editing {
            board = board
                .child(section_title("board-archive-heading", "Archived cards", cx))
                .children(
                    project
                        .board
                        .cards
                        .iter()
                        .filter(|c| c.archived)
                        .map(|card| Self::board_card(project, card, editing, cx)),
                );
        }
        let lanes = BoardColumn::ALL
            .into_iter()
            .enumerate()
            .map(|(index, column)| Self::board_lane(project, index, column, editing, cx));
        board
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_start()
                    .gap(t.space.medium)
                    .children(lanes),
            )
            .into_any_element()
    }

    fn board_lane(
        project: &Project,
        index: usize,
        column: BoardColumn,
        editing: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let cards = project
            .board
            .cards
            .iter()
            .filter(|c| !c.archived && c.column == column);
        let count = cards.clone().count();
        let heading = format!("{} ({count})", column.label());
        let id = project.id.clone();
        let highlight = cx.theme().accent;
        v_flex()
            .id(("board-lane", index))
            .test_support()
            .role(Role::Group)
            .aria_label(heading.clone())
            .prefer_width(t.layout.card_min_width)
            .sovra_surface(Surface::Subtle, cx)
            .gap(t.space.small)
            .p(t.space.small)
            .child(div().sovra_text(TextRole::SectionTitle, cx).child(heading))
            .when(count == 0, |lane| {
                lane.child(
                    div()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child("No cards yet"),
                )
            })
            .when(!editing, |lane| {
                lane.drag_over::<DragCard>(move |style, _, _, _| style.bg(highlight))
                    .on_drop(cx.listener(move |view, drag: &DragCard, _, cx| {
                        if id == drag.project {
                            view.change_card(
                                &id,
                                drag.revision,
                                BoardAction::Move {
                                    id: drag.id,
                                    column,
                                },
                                cx,
                            );
                        }
                    }))
            })
            .children(cards.map(|card| Self::board_card(project, card, editing, cx)))
            .into_any_element()
    }

    fn board_card(
        project: &Project,
        card: &BoardCard,
        editing: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let id = card.id;
        let revision = project.board.revision;
        let project_id = project.id.clone();
        let title = card.title.clone();
        let card_label = format!("Card {id} · {title} · {}", card.column.label());
        let mut item = v_flex()
            .id(("board-card", id))
            .test_support()
            .w_full()
            .min_w_0()
            .sovra_surface(Surface::Matte, cx)
            .p(t.space.small)
            .gap(t.space.small)
            .child(
                div()
                    .id(("board-card-title", id))
                    .test_support()
                    .role(Role::Note)
                    .aria_label(card_label)
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .when(!editing && !card.archived, |heading| {
                        heading.cursor_grab().on_drag(
                            DragCard {
                                project: project.id.clone(),
                                revision,
                                id,
                                title: title.clone(),
                            },
                            |drag, _, _, cx| cx.new(|_| drag.clone()),
                        )
                    })
                    .child(design::paragraph(format!("#{id}  {title}"))),
            )
            .when_some(card.reminder, |item, at| {
                let message = format!("Reminder · {}", reminder_text(at));
                item.child(
                    div()
                        .id(("board-reminder-at", id))
                        .test_support()
                        .role(Role::Note)
                        .aria_label(message.clone())
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(design::paragraph(message)),
                )
            })
            .when(!card.details.is_empty(), |item| {
                item.child(
                    div()
                        .id(("board-card-details", id))
                        .test_support()
                        .role(Role::Note)
                        .aria_label(card.details.clone())
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(design::paragraph(card.details.clone())),
                )
            });
        if !editing {
            let mut actions = h_flex().w_full().flex_wrap().gap(t.space.compact);
            if !card.archived {
                let edit = card.clone();
                let edit_project = project.id.clone();
                actions = actions.child(
                    design::button(("board-edit", id), "Edit", cx)
                        .small()
                        .ghost()
                        .accessibility_label(format!("Edit {title}"))
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.write_card(&edit_project, Some(edit.clone()), window, cx);
                        })),
                );
                let mut moves = h_flex()
                    .w_full()
                    .items_center()
                    .flex_wrap()
                    .gap(t.space.compact)
                    .child(div().sovra_text(TextRole::Caption, cx).child("Move to"));
                for column in BoardColumn::ALL {
                    if column == card.column {
                        continue;
                    }
                    let key = match column {
                        BoardColumn::ToDo => "board-todo",
                        BoardColumn::InProgress => "board-progress",
                        BoardColumn::Done => "board-done",
                    };
                    let target = project.id.clone();
                    moves = moves.child(
                        design::button((key, id), column.label(), cx)
                            .small()
                            .accessibility_label(format!("Move {title} to {}", column.label()))
                            .on_click(cx.listener(
                                move |view, click: &gpui_kit::ClickEvent, _, cx| {
                                    // A second click can land on the card sliding into this place.
                                    if click.click_count() != 1 {
                                        return;
                                    }
                                    view.change_card(
                                        &target,
                                        revision,
                                        BoardAction::Move { id, column },
                                        cx,
                                    );
                                },
                            )),
                    );
                }
                item = item.child(moves);
            }
            let (key, label, action) = if card.archived {
                ("board-restore", "Restore", BoardAction::Restore { id })
            } else {
                ("board-archive", "Archive", BoardAction::Archive { id })
            };
            item = item.child(
                actions.child(
                    design::button((key, id), label, cx)
                        .small()
                        .ghost()
                        .accessibility_label(format!("{label} {title}"))
                        .on_click(
                            cx.listener(move |view, click: &gpui_kit::ClickEvent, _, cx| {
                                if click.click_count() == 1 {
                                    view.change_card(&project_id, revision, action.clone(), cx);
                                }
                            }),
                        ),
                ),
            );
        }
        item.into_any_element()
    }
}
