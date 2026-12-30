//! A board belongs to exactly one project. Every mutation targets the board
//! revision the person saw, including a drag that outlives a chat update.
use std::collections::BTreeMap;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _,
    button::ButtonVariants as _,
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    popover::Popover,
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Role,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, Window, div,
    prelude::FluentBuilder as _,
};
use sovra_core::projects::{
    BoardAction, BoardCard, BoardColumn, Project, ProjectCommand, parse_reminder,
};
use sovra_core::{Command, LocalTime};

use super::{PageFocus, Panel, ProjectsView, ROW_PAUSE, caption, fill, parts, section_title};
use crate::RuntimeClient;
use crate::design::{self, FitsPane as _, SovraStyled as _, Surface, TextRole};
use crate::widgets::record_fields::{input, textarea};

#[derive(Default)]
pub(super) struct BoardState {
    drafts: BTreeMap<String, Draft>,
    pub(super) archived: bool,
    /// Cards ticked on the project's page, with the column each came from. They
    /// stay on the page until it is left, so that a slip can be taken back.
    ticked: BTreeMap<u64, BoardColumn>,
    /// The card whose menu is open.
    menu: Option<u64>,
    /// The card whose menu was opened last.
    menu_of: Option<u64>,
    /// The card that was ticked or moved last, and when.
    pressed: Option<(u64, std::time::Instant)>,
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
    /// Whether the person did anything here that would be lost.
    fn changed(&self, cx: &App) -> bool {
        let (title, details, reminder) =
            self.original
                .as_ref()
                .map_or_else(Default::default, |card| {
                    (
                        card.title.clone(),
                        card.details.clone(),
                        card.reminder.map(reminder_text).unwrap_or_default(),
                    )
                });
        self.saving.is_some()
            || self.title.read(cx).value() != title
            || self.details.read(cx).value() != details
            || self.reminder.read(cx).value() != reminder
    }

    fn stale(&self, project: &Project) -> bool {
        self.original
            .as_ref()
            .is_some_and(|card| !project.board.cards.contains(card))
    }
}

impl BoardState {
    /// Lets go of what was opened and not changed.
    pub(super) fn drop_unchanged(&mut self, cx: &App) {
        self.drafts.retain(|_, draft| draft.changed(cx));
    }

    /// What the card being written is called, for the way back to it.
    pub(super) fn draft_name(&self, project: &str, cx: &App) -> Option<String> {
        let draft = self.drafts.get(project)?;
        let title = draft.title.read(cx).value();
        let title = title.trim();
        Some(if title.is_empty() {
            "a new task".to_owned()
        } else {
            title.to_owned()
        })
    }

    /// Whether this card is the one being written: it already has its line.
    pub(super) fn drafting(&self, project: &str, card: u64) -> bool {
        self.drafts
            .get(project)
            .and_then(|draft| draft.original.as_ref())
            .is_some_and(|original| original.id == card)
    }

    pub(super) fn ticked(&self, card: u64) -> bool {
        self.ticked.contains_key(&card)
    }

    pub(super) fn forget_ticks(&mut self) {
        self.ticked.clear();
        self.menu = None;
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
    /// Opens the board with an empty card to write, or with the new one that
    /// was being written.
    pub(super) fn new_task(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.open_id(cx) else { return };
        self.board_now(&id, cx);
        if !self.card_in_the_way(&id, None, cx) {
            self.focus = PageFocus::Kept;
            self.write_card(&id, None, window, cx);
        }
    }

    /// Whether another card is open here with words that are not saved, or
    /// `wanted` itself is. Says so when it is another one. `None` is a new one.
    fn card_in_the_way(&mut self, id: &str, wanted: Option<u64>, cx: &mut Context<Self>) -> bool {
        self.board.drop_unchanged(cx);
        let Some(draft) = self.board.drafts.get(id) else {
            return false;
        };
        if draft.original.as_ref().map(|card| card.id) != wanted {
            self.say(
                "Finish or cancel your current card before editing another one.".into(),
                cx,
            );
        }
        true
    }

    /// Opens one card on the board, to read all of it or change it.
    pub(super) fn open_card(
        &mut self,
        id: &str,
        number: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let card = self.shell.upgrade().and_then(|shell| {
            let state = &shell.read(cx).state.projects;
            let project = state.opened().filter(|project| project.id == id)?;
            let cards = &project.board.cards;
            cards.iter().find(|card| card.id == number).cloned()
        });
        self.board_now(id, cx);
        if self.card_in_the_way(id, Some(number), cx) {
            // It says so, or it is the one that was asked for.
        } else if let Some(card) = card {
            if card.archived {
                self.board.archived = true;
                self.say("Restore this card before editing it.".into(), cx);
            } else {
                self.focus = PageFocus::Kept;
                self.write_card(id, Some(card), window, cx);
            }
        } else {
            self.say(
                "I couldn’t find that card. Choose one on the board.".into(),
                cx,
            );
        }
    }

    /// Whether this is the second press of a double-click. It must not undo the
    /// first one, nor land on the card that slid into its place on the board.
    fn pressed_twice(&mut self, id: u64, cx: &App) -> bool {
        let now = cx.background_executor().now();
        let twice = self.board.pressed.is_some_and(|(card, at)| {
            (card == id || self.panel == Panel::Board) && now.duration_since(at) < ROW_PAUSE
        });
        if !twice {
            self.board.pressed = Some((id, now));
        }
        twice
    }

    /// Finishes a card, or takes that back.
    pub(super) fn tick(
        &mut self,
        project: &str,
        revision: u64,
        id: u64,
        from: BoardColumn,
        done: bool,
        cx: &mut Context<Self>,
    ) {
        if self.pressed_twice(id, cx) {
            return;
        }
        let column = if done {
            BoardColumn::Done
        } else {
            self.board
                .ticked
                .get(&id)
                .copied()
                .unwrap_or(BoardColumn::ToDo)
        };
        if self.change_card(project, revision, BoardAction::Move { id, column }, cx) && done {
            self.board.ticked.insert(id, from);
        }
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
        // The project's own page ticks cards, too.
        let here = matches!(self.panel, Panel::Board | Panel::Closed);
        if self.open_id(cx).as_deref() != Some(id) || !here {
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
            .gap(t.space.medium)
            .when(stale, |form| {
                form.child(parts::problem("board-conflict", conflict, None, cx))
            })
            .child(parts::field(
                "Title",
                Input::new(&draft.title)
                    .id("board-title")
                    .aria_label("Card title")
                    .disabled(saving),
                cx,
            ))
            .child(parts::field(
                "Details (optional)",
                div().id("board-details").test_support().w_full().child(
                    Textarea::new(&draft.details)
                        .aria_label("Card details")
                        .disabled(saving),
                ),
                cx,
            ))
            .child(parts::field(
                "Remind me (optional)",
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
                        row.items_center().child(design::in_sight(
                            design::text_button("board-reminder-clear", "Clear", cx)
                                .mx_0()
                                .accessibility_label("Clear reminder")
                                .disabled(saving)
                                .on_click(cx.listener(move |_, _, window, cx| {
                                    reminder.update(cx, |input, cx| {
                                        input.set_value("", window, cx);
                                        input.focus(window, cx);
                                    });
                                    cx.notify();
                                })),
                        ))
                    }),
                cx,
            ))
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
                    .child(design::in_sight(design::resting(
                        design::action_button("board-save", save, cx).on_click(cx.listener(
                            move |view, _, _, cx| {
                                view.save_card(&save_id, stale, cx);
                            },
                        )),
                        saving || draft.title.read(cx).value().trim().is_empty(),
                        cx,
                    )))
                    .child(design::in_sight(design::resting(
                        design::calm_button("board-cancel", "Cancel", cx).on_click(cx.listener(
                            move |view, _, _, cx| {
                                view.board.drafts.remove(&cancel_id);
                                cx.notify();
                            },
                        )),
                        saving,
                        cx,
                    ))),
            )
            .into_any_element()
    }

    pub(super) fn board_panel(&self, project: &Project, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let draft = self.board.drafts.get(&project.id);
        let archived = project.board.cards.iter().filter(|c| c.archived).count();
        let mut actions = Vec::new();
        if draft.is_none() {
            if archived > 0 {
                actions.push(
                    design::in_sight(
                        design::button("board-archived", format!("Archived ({archived})"), cx)
                            .ghost()
                            .text_color(t.text_secondary)
                            .selected(self.board.archived)
                            .toggled(self.board.archived)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.board.archived = !view.board.archived;
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
                );
            }
            let id = project.id.clone();
            actions.push(
                design::in_sight(
                    design::calm_button("board-add", "Add card", cx)
                        .icon(IconName::Plus)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.write_card(&id, None, window, cx);
                        })),
                )
                .into_any_element(),
            );
        }
        let mut board = v_flex()
            .id("project-board-panel")
            .test_support()
            .role(Role::Group)
            .aria_label(format!("Task board for {}", project.name))
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .child(parts::panel_head(
                Self::back(cx),
                "board-heading",
                "Tasks",
                actions,
                cx,
            ));
        if let Some(draft) = draft {
            board = board.child(Self::card_editor(project, draft, cx));
        } else {
            let hint = project.board.cards.iter().find(|card| !card.archived).map_or_else(
                || "Choose Add card or type “Add todo to pick tiles tomorrow at 9am” in chat.".to_owned(),
                |card| {
                    let target = if card.column == BoardColumn::Done { "To do" } else { "Done" };
                    format!("Tick a card when it is done, or drag it by its title. In chat, try “Move card #{} to {target}”.", card.id)
                });
            board = board.child(caption("board-help", hint, cx));
        }
        let editing = draft.is_some();
        if self.board.archived && !editing {
            board = board
                .child(section_title("board-archive-heading", "Archived cards", cx))
                .child(
                    v_flex().w_full().min_w_0().gap(t.space.small).children(
                        project
                            .board
                            .cards
                            .iter()
                            .filter(|c| c.archived)
                            .map(|card| self.board_card(project, card, editing, cx)),
                    ),
                );
        }
        let lanes = BoardColumn::ALL
            .into_iter()
            .enumerate()
            .map(|(index, column)| self.board_lane(project, index, column, editing, cx));
        board
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    // A short column is as high as the longest one beside it, so
                    // a card can be let go anywhere under its heading.
                    .items_stretch()
                    .gap(t.space.medium)
                    .children(lanes),
            )
            .into_any_element()
    }

    fn board_lane(
        &self,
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
        let id = project.id.clone();
        let highlight = cx.theme().accent;
        v_flex()
            .id(("board-lane", index))
            .test_support()
            .role(Role::Group)
            .aria_label(format!("{} ({count})", column.label()))
            .prefer_width(t.layout.kanban_lane_width)
            .rounded(t.radius.card)
            .gap(t.space.small)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_baseline()
                    .gap(t.space.compact)
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .sovra_text(TextRole::Item, cx)
                            .child(column.label()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .sovra_text(TextRole::Detail, cx)
                            .text_color(t.text_secondary)
                            .child(count.to_string()),
                    ),
            )
            .when(count == 0, |lane| {
                lane.child(
                    div()
                        .py(t.space.small)
                        .sovra_text(TextRole::Detail, cx)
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
            .children(cards.map(|card| self.board_card(project, card, editing, cx)))
            .into_any_element()
    }

    /// One card: a box that finishes it, its words, which open it, and a menu
    /// with what else can be done.
    fn board_card(
        &self,
        project: &Project,
        card: &BoardCard,
        editing: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let id = card.id;
        let revision = project.board.revision;
        let done = card.column == BoardColumn::Done;
        let title = card.title.clone();
        let quiet = |key: &'static str, words: String| {
            div()
                .id((key, id))
                .test_support()
                .role(Role::Note)
                .aria_label(words.clone())
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Detail, cx)
                .text_color(t.text_secondary)
                .child(design::paragraph(words))
        };
        let name = div()
            .id(("board-card-title", id))
            .test_support()
            .aria_label(format!("Card {id} · {title} · {}", card.column.label()))
            .w_full()
            .min_w_0()
            .whitespace_normal()
            .sovra_text(TextRole::Body, cx)
            .font_weight(FontWeight::MEDIUM)
            .when(done, |name| name.text_color(t.text_secondary))
            .child(design::paragraph(title.clone()));
        let name = if editing || card.archived {
            name.role(Role::Note).into_any_element()
        } else {
            let open_project = project.id.clone();
            let name = name
                .role(Role::Button)
                .tab_index(0)
                .cursor_pointer()
                .rounded(t.board.chip_radius)
                .hover(|name| name.text_color(cx.theme().link))
                .focus_visible(|name| name.bg(t.board.accent_soft))
                .on_click(cx.listener(move |view, click: &ClickEvent, window, cx| {
                    // The second click on a menu that closed can land here.
                    if click.click_count() == 1 {
                        view.open_card(&open_project, id, window, cx);
                    }
                }))
                .on_drag(
                    DragCard {
                        project: project.id.clone(),
                        revision,
                        id,
                        title: title.clone(),
                    },
                    |drag, _, _, cx| cx.new(|_| drag.clone()),
                );
            name.into_any_element()
        };
        let words = v_flex()
            .flex_1()
            .min_w_0()
            .gap(t.space.hair)
            .child(name)
            .child(match card.reminder {
                Some(at) => quiet(
                    "board-reminder-at",
                    format!("#{id} · Reminder {}", reminder_text(at)),
                ),
                None => quiet("board-card-number", format!("#{id}")),
            })
            .when(!card.details.is_empty(), |words| {
                words.child(quiet("board-card-details", card.details.clone()))
            });
        let mut item = h_flex()
            .id(("board-card", id))
            .test_support()
            .w_full()
            .min_w_0()
            .items_start()
            .gap(t.space.small)
            .p(t.space.small)
            .rounded(t.radius.card)
            .bg(t.board.surface);
        if !editing && !card.archived {
            let (tick_project, from) = (project.id.clone(), card.column);
            item = item.child(design::group_in_sight(
                div()
                    .id(("board-tick-box", id))
                    .flex_shrink_0()
                    .pt(t.space.hair)
                    .child(
                        Checkbox::new(("board-tick", id))
                            .cursor_pointer()
                            .checked(done)
                            .accessibility_label(format!("{title} is done"))
                            .on_click(cx.listener(move |view, on: &bool, _, cx| {
                                view.tick(&tick_project, revision, id, from, *on, cx);
                            })),
                    ),
            ));
        }
        item = item.child(words);
        if !editing {
            item = item.child(if card.archived {
                Self::card_action(project, "board-restore", "Restore", card, cx)
            } else {
                self.card_menu(project, card, cx)
            });
        }
        item.into_any_element()
    }

    /// **Restore** on a card that was put away. It has nothing else.
    fn card_action(
        project: &Project,
        key: &'static str,
        words: &'static str,
        card: &BoardCard,
        cx: &Context<Self>,
    ) -> AnyElement {
        let (project_id, revision, id) = (project.id.clone(), project.board.revision, card.id);
        design::in_sight(
            design::text_button((key, id), words, cx)
                .mx_0()
                .flex_shrink_0()
                .accessibility_label(format!("{words} {}", card.title))
                .on_click(cx.listener(move |view, click: &ClickEvent, _, cx| {
                    // A second click can land on the card sliding into this place.
                    if click.click_count() == 1 {
                        view.change_card(&project_id, revision, BoardAction::Restore { id }, cx);
                    }
                })),
        )
        .into_any_element()
    }

    fn card_menu(&self, project: &Project, card: &BoardCard, cx: &Context<Self>) -> AnyElement {
        let id = card.id;
        let view = cx.entity().downgrade();
        let project_id = project.id.clone();
        Popover::new(("board-menu", id))
            .anchor(gpui_kit::Anchor::TopRight)
            .open(self.board.menu == Some(id))
            .on_open_change(cx.listener(move |view, open: &bool, _, cx| {
                if *open {
                    view.board.menu = Some(id);
                    view.board.menu_of = Some(id);
                } else if view.board.menu == Some(id) {
                    view.board.menu = None;
                    view.menu_closed = Some(view.card_focus.clone());
                }
                cx.notify();
            }))
            .trigger(
                design::quiet_icon_button(
                    ("board-more", id),
                    IconName::Ellipsis,
                    format!("More for {}", card.title),
                    cx,
                )
                .toggled(self.board.menu == Some(id))
                .when(self.board.menu_of == Some(id), |button| {
                    button.track_focus(&self.card_focus)
                })
                .tooltip("Edit, move or archive"),
            )
            .content(move |_, _, cx| {
                let items = view
                    .update(cx, |view, cx| view.card_menu_items(&project_id, id, cx))
                    .unwrap_or_else(|_| div().into_any_element());
                parts::floating("board-menu-popup", items)
            })
            .into_any_element()
    }

    fn card_menu_items(&self, project: &str, id: u64, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let found = self.shell.upgrade().and_then(|shell| {
            let state = &shell.read(cx).state.projects;
            let project = state.opened().filter(|p| p.id == project)?;
            let card = project.board.cards.iter().find(|card| card.id == id)?;
            Some((project.board.revision, card.clone()))
        });
        let Some((revision, card)) = found else {
            return div().into_any_element();
        };
        let press = |key: &'static str, words: String, spoken: String, action: BoardAction| {
            let project = project.to_owned();
            design::button((key, id), words, cx)
                .ghost()
                .w_full()
                .justify_start()
                .px(t.space.small)
                .min_h(t.layout.compact_control_height)
                .font_weight(FontWeight::NORMAL)
                .accessibility_label(spoken)
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.board.menu = None;
                    view.pressed_twice(id, cx);
                    view.change_card(&project, revision, action.clone(), cx);
                    cx.notify();
                }))
        };
        let edit_project = project.to_owned();
        let title = &card.title;
        v_flex()
            .id("board-card-menu")
            .test_support()
            .role(Role::Group)
            .aria_label(format!("More for {title}"))
            .w(t.layout.composer_menu_width)
            .gap(t.space.hair)
            .child(
                design::button(("board-edit", id), "Edit", cx)
                    .ghost()
                    .w_full()
                    .justify_start()
                    .px(t.space.small)
                    .min_h(t.layout.compact_control_height)
                    .font_weight(FontWeight::NORMAL)
                    .accessibility_label(format!("Edit {title}"))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.board.menu = None;
                        view.open_card(&edit_project, id, window, cx);
                    })),
            )
            .children(
                BoardColumn::ALL
                    .into_iter()
                    .filter(|column| *column != card.column)
                    .map(|column| {
                        press(
                            match column {
                                BoardColumn::ToDo => "board-todo",
                                BoardColumn::InProgress => "board-progress",
                                BoardColumn::Done => "board-done",
                            },
                            format!("Move to {}", column.label()),
                            format!("Move {title} to {}", column.label()),
                            BoardAction::Move { id, column },
                        )
                    }),
            )
            .child(press(
                "board-archive",
                "Archive".to_owned(),
                format!("Archive {title}"),
                BoardAction::Archive { id },
            ))
            .into_any_element()
    }
}
