//! A project owns one or more named boards. Every mutation targets the active
//! board's revision, including drags and cross-board moves that outlive a chat update.
use std::collections::BTreeMap;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _,
    button::ButtonVariants as _,
    h_flex,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    v_flex,
};
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Role, StatefulInteractiveElement as _, Styled as _, Subscription,
    TestSupportExt as _, Window, div, prelude::FluentBuilder as _, relative,
};
use sovra_core::projects::{
    BOARD_COLOR_COUNT, BoardAction, BoardCard, BoardColumn, Project, ProjectBoard, ProjectCommand,
    board_name_valid, parse_reminder,
};
use sovra_core::{Command, LocalTime};

use super::{Panel, ProjectsView, caption, fill, section_title};
use crate::RuntimeClient;
use crate::design::{self, FitsPane as _, SovraStyled as _, Surface, TextRole, TileTone};
use crate::widgets::record_fields::{input, textarea};

const COLOR_NAMES: [&str; 6] = ["Violet", "Sky", "Green", "Amber", "Pink", "Teal"];

#[derive(Default)]
pub(super) struct BoardState {
    selected: BTreeMap<String, String>,
    pending_select: Option<(String, String)>,
    drafts: BTreeMap<(String, String), Draft>,
    board_form: Option<BoardForm>,
    confirm_delete: Option<String>,
    moving_card: Option<u64>,
    pub(super) archived: bool,
}

struct BoardForm {
    project_id: String,
    editing_board_id: Option<String>,
    name: Entity<InputState>,
    color_index: u8,
    _sub: Subscription,
}

struct Draft {
    original: Option<BoardCard>,
    default_column: BoardColumn,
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

fn board_tone(color_index: u8, cx: &gpui_kit::App) -> TileTone {
    let t = design::tokens(cx);
    t.tiles.categories[color_index as usize % t.tiles.categories.len()]
}

fn lane_tone(column: BoardColumn, cx: &gpui_kit::App) -> TileTone {
    let t = design::tokens(cx);
    match column {
        BoardColumn::ToDo => t.tiles.neutral,
        BoardColumn::InProgress => t.tiles.categories[1],
        BoardColumn::Done => t.tiles.categories[2],
    }
}

impl Draft {
    fn stale(&self, board: &ProjectBoard) -> bool {
        self.original
            .as_ref()
            .is_some_and(|card| !board.cards.contains(card))
    }
}

impl BoardState {
    pub(super) fn editing(&self, id: &str) -> bool {
        self.drafts.keys().any(|(pid, _)| pid == id)
    }

    pub(super) fn active_board<'a>(&self, project: &'a Project) -> &'a ProjectBoard {
        self.selected
            .get(&project.id)
            .and_then(|bid| project.board_by_id(bid))
            .unwrap_or(&project.board)
    }

    pub(super) fn select_board(&mut self, project_id: &str, board_id: &str) {
        self.selected
            .insert(project_id.to_owned(), board_id.to_owned());
        self.archived = false;
        self.confirm_delete = None;
        self.moving_card = None;
    }

    pub(super) fn close_open_editor(&mut self, project_id: &str) -> bool {
        if self
            .board_form
            .as_ref()
            .is_some_and(|form| form.project_id == project_id)
        {
            self.board_form = None;
            return true;
        }
        if self.moving_card.take().is_some() {
            return true;
        }
        if self.confirm_delete.take().is_some() {
            return true;
        }
        false
    }

    /// Keep an unacknowledged draft through navigation, failed saves and
    /// unrelated updates. Only the expected result can clear it.
    pub(super) fn sync(&mut self, project: Option<&Project>, failures: u64) {
        let Some(project) = project else { return };
        if let Some((pid, bid)) = self.pending_select.clone()
            && pid == project.id
            && project.board_by_id(&bid).is_some()
        {
            self.selected.insert(pid, bid);
            self.pending_select = None;
            self.board_form = None;
        }
        if let Some(selected) = self.selected.get(&project.id)
            && project.board_by_id(selected).is_none()
        {
            self.selected
                .insert(project.id.clone(), project.board.id.clone());
            self.archived = false;
            self.confirm_delete = None;
            self.moving_card = None;
        }
        let active = self.active_board(project);
        if !active.cards.iter().any(|card| card.archived) {
            self.archived = false;
        }
        let mut clear_drafts = Vec::new();
        for ((pid, bid), draft) in &mut self.drafts {
            if pid != &project.id {
                continue;
            }
            let Some(board) = project.board_by_id(bid) else {
                clear_drafts.push((pid.clone(), bid.clone()));
                continue;
            };
            if let Some(pending) = &draft.saving {
                if board.revision > pending.revision && board.cards.contains(&pending.expected) {
                    clear_drafts.push((pid.clone(), bid.clone()));
                } else if failures > pending.failures || board.revision > pending.revision {
                    draft.saving = None;
                }
            }
        }
        for key in clear_drafts {
            self.drafts.remove(&key);
        }
    }
}

#[derive(Clone)]
struct DragCard {
    project: String,
    board_id: String,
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
        let active = project.active_card_count();
        let word = if project.board_count() > 1 {
            "Boards"
        } else {
            "Board"
        };
        let label = if active == 0 {
            word.to_owned()
        } else {
            format!("{word} ({active})")
        };
        design::button("project-board", label, cx)
            .small()
            .ghost()
            .icon(IconName::LayoutGrid)
            .tooltip("Keep track of this project’s tasks across one or more boards")
            .selected(self.panel == Panel::Board)
            .toggled(self.panel == Panel::Board)
            .on_click(cx.listener(|view, _, _, cx| view.toggle(Panel::Board, cx)))
    }

    fn open_board_form(
        &mut self,
        project: &Project,
        editing: Option<&ProjectBoard>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name =
            cx.new(|cx| InputState::new(window, cx).placeholder("e.g. Design, Launch, Sprint 1"));
        let color_index = editing.map_or_else(
            || u8::try_from(project.board_count() % usize::from(BOARD_COLOR_COUNT)).unwrap_or(0),
            |b| b.color_index % BOARD_COLOR_COUNT,
        );
        name.update(cx, |state, cx| {
            if let Some(board) = editing {
                fill(state, board.name.clone(), window, cx);
            }
            state.focus(window, cx);
        });
        let project_id = project.id.clone();
        let sub = cx.subscribe_in(
            &name,
            window,
            move |view: &mut Self, _, event: &InputEvent, _, cx| match event {
                InputEvent::PressEnter { .. } if view.panel == Panel::Board => {
                    view.save_board_form(&project_id, cx);
                }
                InputEvent::Change => cx.notify(),
                _ => {}
            },
        );
        self.board.confirm_delete = None;
        self.board.moving_card = None;
        self.board.board_form = Some(BoardForm {
            project_id: project.id.clone(),
            editing_board_id: editing.map(|b| b.id.clone()),
            name,
            color_index,
            _sub: sub,
        });
        self.scroll.set_offset(gpui_kit::Point::default());
        cx.notify();
    }

    fn save_board_form(&mut self, project_id: &str, cx: &mut Context<Self>) {
        let Some(form) = self.board.board_form.as_ref() else {
            return;
        };
        if form.project_id != project_id {
            return;
        }
        let raw = form.name.read(cx).value().to_string();
        let name = match board_name_valid(&raw) {
            Ok(name) => name,
            Err(problem) => {
                self.say(problem.0, cx);
                return;
            }
        };
        let color_index = form.color_index % BOARD_COLOR_COUNT;
        let editing = form.editing_board_id.clone();
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let command = if let Some(board_id) = editing {
            ProjectCommand::RenameBoard {
                id: project_id.to_owned(),
                board_id,
                name,
                color_index,
            }
        } else {
            let board_id = shell.update(cx, |shell, _| {
                format!("board-{}", shell.state.fresh_project_id())
            });
            self.board.pending_select = Some((project_id.to_owned(), board_id.clone()));
            ProjectCommand::CreateBoard {
                id: project_id.to_owned(),
                board_id,
                name,
                color_index,
            }
        };
        if cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Projects(command))
            .is_err()
        {
            self.board.pending_select = None;
            self.say("Couldn’t save that board. Try again.".into(), cx);
            return;
        }
        self.board.board_form = None;
        cx.notify();
    }

    pub(super) fn write_card(
        &mut self,
        id: &str,
        original: Option<BoardCard>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let (board_id, default_column) = {
            let state = &shell.read(cx).state;
            let Some(project) = state.projects.opened().filter(|p| p.id == id) else {
                return;
            };
            let target_board = original
                .as_ref()
                .and_then(|c| project.find_card(c.id).map(|(b, _)| b.id.clone()))
                .unwrap_or_else(|| self.board.active_board(project).id.clone());
            let col = original.as_ref().map_or(BoardColumn::ToDo, |c| c.column);
            (target_board, col)
        };
        self.board.select_board(id, &board_id);
        self.write_card_in(id, &board_id, default_column, original, window, cx);
    }

    fn write_card_in(
        &mut self,
        id: &str,
        board_id: &str,
        default_column: BoardColumn,
        original: Option<BoardCard>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = (id.to_owned(), board_id.to_owned());
        if self.open_id(cx).as_deref() != Some(id) || self.board.drafts.contains_key(&key) {
            return;
        }
        self.board.board_form = None;
        self.board.confirm_delete = None;
        self.board.moving_card = None;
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
        let target_board = board_id.to_owned();
        let listen = move |view: &mut Self,
                           _: &Entity<InputState>,
                           event: &InputEvent,
                           _: &mut Window,
                           cx: &mut Context<Self>| match event {
            InputEvent::PressEnter { .. } if view.panel == Panel::Board => {
                view.save_card(&project, &target_board, false, cx);
            }
            InputEvent::Change => cx.notify(),
            _ => {}
        };
        let events = [
            cx.subscribe_in(&title, window, listen.clone()),
            cx.subscribe_in(&reminder, window, listen),
        ];
        self.board.drafts.insert(
            key,
            Draft {
                original,
                default_column,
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

    fn save_card(&mut self, id: &str, board_id: &str, save_as_new: bool, cx: &mut Context<Self>) {
        let key = (id.to_owned(), board_id.to_owned());
        let Some(draft) = self
            .board
            .drafts
            .get(&key)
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
        let Some(board) = project.board_by_id(board_id) else {
            self.board.drafts.remove(&key);
            self.say("That board is no longer here.".into(), cx);
            return;
        };
        if draft.stale(board) && !save_as_new {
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
        let column = original.map_or(draft.default_column, |card| card.column);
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
                column,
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
                column,
            }
        };
        let next_id = project
            .all_cards()
            .map(|(_, c)| c.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        let expected = match board.preview_with_next_id(&action, next_id) {
            Ok(card) => card,
            Err(message) => {
                self.say(message.0, cx);
                return;
            }
        };
        if draft.original.as_ref() == Some(&expected) && !draft.stale(board) {
            self.board.drafts.remove(&key);
            cx.notify();
            return;
        }
        let revision = board.revision;
        let failures = shell.read(cx).state.projects.failed_updates;
        if self.change_card(id, board_id, revision, action, cx)
            && let Some(draft) = self.board.drafts.get_mut(&key)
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
        board_id: &str,
        revision: u64,
        action: BoardAction,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.open_id(cx).as_deref() != Some(id) || self.panel != Panel::Board {
            return false;
        }
        let command = ProjectCommand::Board {
            id: id.to_owned(),
            board_id: Some(board_id.to_owned()),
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

    fn move_card_board(&mut self, id: &str, command: ProjectCommand, cx: &mut Context<Self>) {
        if self.open_id(cx).as_deref() != Some(id) || self.panel != Panel::Board {
            return;
        }
        if cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Projects(command))
            .is_err()
        {
            self.say("Couldn’t move that card. Try again.".into(), cx);
            return;
        }
        self.board.moving_card = None;
        cx.notify();
    }

    fn delete_board(&mut self, id: &str, board_id: &str, cx: &mut Context<Self>) {
        if self.board.confirm_delete.as_deref() != Some(board_id) {
            self.board.confirm_delete = Some(board_id.to_owned());
            cx.notify();
            return;
        }
        let command = ProjectCommand::DeleteBoard {
            id: id.to_owned(),
            board_id: board_id.to_owned(),
        };
        if cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Projects(command))
            .is_err()
        {
            self.say("Couldn’t delete that board. Try again.".into(), cx);
            return;
        }
        self.board.confirm_delete = None;
        self.board
            .drafts
            .remove(&(id.to_owned(), board_id.to_owned()));
        cx.notify();
    }

    fn board_switcher(project: &Project, active: &ProjectBoard, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let project_id = project.id.clone();
        let mut row = h_flex()
            .id("board-switcher")
            .test_support()
            .role(Role::Group)
            .aria_label("Boards in this project")
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.compact);
        for (index, board) in project.boards().enumerate() {
            let is_active = board.id == active.id;
            let count = board.cards.iter().filter(|c| !c.archived).count();
            let tone = board_tone(board.color_index, cx);
            let label = if count == 0 {
                board.name.clone()
            } else {
                format!("{} · {count}", board.name)
            };
            let bid = board.id.clone();
            let pid = project_id.clone();
            row = row.child(
                design::button(("board-tab", index), label, cx)
                    .small()
                    .ghost()
                    .selected(is_active)
                    .toggled(is_active)
                    .accessibility_label(format!(
                        "{}, {count} active {}",
                        board.name,
                        if count == 1 { "card" } else { "cards" }
                    ))
                    .child(
                        div()
                            .w(t.space.small)
                            .h(t.space.small)
                            .rounded(t.radius.pill)
                            .bg(tone.foreground),
                    )
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.board.board_form = None;
                        view.board.select_board(&pid, &bid);
                        cx.notify();
                    })),
            );
        }
        let new_project = project.clone();
        row = row.child(
            design::button("board-new", "New board", cx)
                .small()
                .ghost()
                .icon(IconName::Plus)
                .tooltip("Create another board in this project")
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.open_board_form(&new_project, None, window, cx);
                })),
        );
        row.into_any_element()
    }

    fn board_form_panel(form: &BoardForm, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let is_edit = form.editing_board_id.is_some();
        let pid = form.project_id.clone();
        let save_pid = pid;
        let swatches = h_flex()
            .id("board-color-picker")
            .test_support()
            .w_full()
            .flex_wrap()
            .items_center()
            .gap(t.space.small)
            .children(COLOR_NAMES.into_iter().enumerate().map(|(i, name)| {
                let selected = form.color_index as usize == i;
                let tone = t.tiles.categories[i];
                design::button(("board-color", i), name, cx)
                    .small()
                    .selected(selected)
                    .toggled(selected)
                    .accessibility_label(format!("{name} board colour"))
                    .when(selected, |btn| btn.icon(IconName::Check))
                    .child(
                        div()
                            .w(t.space.small)
                            .h(t.space.small)
                            .rounded(t.radius.pill)
                            .bg(tone.foreground),
                    )
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if let Some(form) = view.board.board_form.as_mut() {
                            form.color_index = u8::try_from(i).unwrap_or(0);
                            cx.notify();
                        }
                    }))
            }));
        v_flex()
            .id("board-form")
            .test_support()
            .w_full()
            .min_w_0()
            .max_w(t.layout.reading_width)
            .sovra_surface(Surface::Matte, cx)
            .gap(t.space.small)
            .p(t.space.medium)
            .child(section_title(
                "board-form-heading",
                if is_edit {
                    "Rename & style board"
                } else {
                    "Create a new board"
                },
                cx,
            ))
            .child("Board name")
            .child(
                Input::new(&form.name)
                    .id("board-name-input")
                    .aria_label("Board name"),
            )
            .child("Colour")
            .child(swatches)
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        design::primary_button(
                            "board-form-save",
                            if is_edit {
                                "Save board"
                            } else {
                                "Create board"
                            },
                            cx,
                        )
                        .disabled(form.name.read(cx).value().trim().is_empty())
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.save_board_form(&save_pid, cx);
                        })),
                    )
                    .child(design::button("board-form-cancel", "Cancel", cx).on_click(
                        cx.listener(|view, _, _, cx| {
                            view.board.board_form = None;
                            cx.notify();
                        }),
                    )),
            )
            .into_any_element()
    }

    fn card_editor(
        project: &Project,
        board: &ProjectBoard,
        draft: &Draft,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let save_id = project.id.clone();
        let save_board = board.id.clone();
        let cancel_key = (project.id.clone(), board.id.clone());
        let saving = draft.saving.is_some();
        let stale = draft.stale(board);
        let save = if saving {
            "Saving…"
        } else if stale {
            "Save as new card"
        } else {
            "Save card"
        };
        let conflict = "This card changed while you were writing. Save your version as a new card or cancel to keep the other version.";
        let heading = if draft.original.is_some() {
            "Edit card".to_owned()
        } else {
            format!(
                "New card in {} · {}",
                board.name,
                draft.default_column.label()
            )
        };
        v_flex()
            .id("board-editor")
            .test_support()
            .w_full()
            .min_w_0()
            .max_w(t.layout.reading_width)
            .sovra_surface(Surface::Matte, cx)
            .gap(t.space.small)
            .p(t.space.medium)
            .child(section_title("board-editor-heading", heading, cx))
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
                                view.save_card(&save_id, &save_board, stale, cx);
                            })),
                    )
                    .child(
                        design::button("board-cancel", "Cancel", cx)
                            .disabled(saving)
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.board.drafts.remove(&cancel_key);
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn board_panel(&self, project: &Project, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let active_board = self.board.active_board(project);
        let key = (project.id.clone(), active_board.id.clone());
        let draft = self.board.drafts.get(&key);
        let archived = active_board.cards.iter().filter(|c| c.archived).count();
        let active_count = active_board.cards.iter().filter(|c| !c.archived).count();
        let done_count = active_board
            .cards
            .iter()
            .filter(|c| !c.archived && c.column == BoardColumn::Done)
            .count();
        let tone = board_tone(active_board.color_index, cx);
        #[expect(
            clippy::cast_precision_loss,
            reason = "completion bar ratio is visual and bounded to 0.0..=1.0"
        )]
        let progress_ratio = if active_count == 0 {
            0.0
        } else {
            done_count as f32 / active_count as f32
        };
        let summary = if active_count == 0 {
            "No active cards yet".to_owned()
        } else {
            format!("{done_count} of {active_count} done")
        };

        let mut board = v_flex()
            .id("project-board-panel")
            .test_support()
            .role(Role::Group)
            .aria_label(format!("Task boards for {}", project.name))
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .child(Self::board_switcher(project, active_board, cx));

        if let Some(form) = self
            .board
            .board_form
            .as_ref()
            .filter(|f| f.project_id == project.id)
        {
            return board
                .child(Self::board_form_panel(form, cx))
                .into_any_element();
        }

        let add_project_id = project.id.clone();
        let add_board_id = active_board.id.clone();
        let rename_project = project.clone();
        let rename_board = active_board.clone();
        let delete_project_id = project.id.clone();
        let delete_board_id = active_board.id.clone();
        let confirming_delete = self.board.confirm_delete.as_deref() == Some(&active_board.id);
        let delete_label = if !confirming_delete {
            "Delete".to_owned()
        } else if active_board.cards.is_empty() {
            "Delete board?".to_owned()
        } else {
            let n = active_board.cards.len();
            format!("Delete “{}” ({n})?", active_board.name)
        };

        let header = v_flex()
            .id("board-header")
            .test_support()
            .w_full()
            .min_w_0()
            .sovra_surface(Surface::Subtle, cx)
            .p(t.space.medium)
            .gap(t.space.small)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        h_flex()
                            .items_center()
                            .gap(t.space.small)
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .p(t.space.small)
                                    .rounded(t.radius.button)
                                    .bg(tone.background)
                                    .child(
                                        Icon::new(IconName::LayoutGrid)
                                            .small()
                                            .text_color(tone.foreground),
                                    ),
                            )
                            .child(
                                v_flex()
                                    .min_w_0()
                                    .gap(t.space.hair)
                                    .child(section_title(
                                        "board-heading",
                                        active_board.name.clone(),
                                        cx,
                                    ))
                                    .child(
                                        div()
                                            .sovra_text(TextRole::Caption, cx)
                                            .text_color(t.text_secondary)
                                            .child(summary),
                                    ),
                            ),
                    )
                    .when(draft.is_none(), |bar| {
                        bar.child(
                            h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap(t.space.compact)
                                .child(
                                    design::primary_button("board-add", "Add card", cx)
                                        .icon(IconName::Plus)
                                        .on_click(cx.listener(move |view, _, window, cx| {
                                            view.write_card_in(
                                                &add_project_id,
                                                &add_board_id,
                                                BoardColumn::ToDo,
                                                None,
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    design::button("board-rename", "Rename", cx)
                                        .small()
                                        .ghost()
                                        .icon(IconName::Pencil)
                                        .accessibility_label(format!(
                                            "Rename or recolour {}",
                                            active_board.name
                                        ))
                                        .on_click(cx.listener(move |view, _, window, cx| {
                                            view.open_board_form(
                                                &rename_project,
                                                Some(&rename_board),
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                                .when(archived > 0, |bar| {
                                    bar.child(
                                        design::button(
                                            "board-archived",
                                            format!("Archived ({archived})"),
                                            cx,
                                        )
                                        .small()
                                        .selected(self.board.archived)
                                        .toggled(self.board.archived)
                                        .on_click(
                                            cx.listener(|view, _, _, cx| {
                                                view.board.archived = !view.board.archived;
                                                cx.notify();
                                            }),
                                        ),
                                    )
                                })
                                .when(project.board_count() > 1, |bar| {
                                    bar.child(
                                        design::button("board-delete", delete_label, cx)
                                            .small()
                                            .ghost()
                                            .when(!confirming_delete, |btn| {
                                                btn.icon(IconName::Trash)
                                            })
                                            .when(
                                                confirming_delete,
                                                gpui_kit::component::button::ButtonVariants::danger,
                                            )
                                            .accessibility_label(if confirming_delete {
                                                format!("Confirm deleting {}", active_board.name)
                                            } else {
                                                format!("Delete {}", active_board.name)
                                            })
                                            .on_click(cx.listener(move |view, _, _, cx| {
                                                view.delete_board(
                                                    &delete_project_id,
                                                    &delete_board_id,
                                                    cx,
                                                );
                                            })),
                                    )
                                }),
                        )
                    }),
            )
            .when(active_count > 0, |card| {
                card.child(
                    div()
                        .id("board-progress-track")
                        .test_support()
                        .role(Role::Note)
                        .aria_label(format!("{done_count} of {active_count} cards done"))
                        .w_full()
                        .h(t.space.snug)
                        .rounded(t.radius.pill)
                        .bg(t.tiles.neutral.background)
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(relative(progress_ratio))
                                .rounded(t.radius.pill)
                                .bg(t.tiles.categories[2].foreground),
                        ),
                )
            });

        board = board.child(header);

        if let Some(draft) = draft {
            board = board.child(Self::card_editor(project, active_board, draft, cx));
        } else {
            let hint = active_board.cards.iter().find(|card| !card.archived).map_or_else(
                || "Choose Add card, use + on a column, or try “Create board: Design” in chat.".to_owned(),
                |card| {
                    let target = if card.column == BoardColumn::Done { "To do" } else { "Done" };
                    format!("Drag a card by its title or use Move to. In chat, try “Move card #{} to {target}”.", card.id)
                },
            );
            board = board.child(caption("board-help", hint, cx));
        }
        let editing = draft.is_some();
        if self.board.archived && !editing {
            board = board
                .child(section_title("board-archive-heading", "Archived cards", cx))
                .children(
                    active_board
                        .cards
                        .iter()
                        .filter(|c| c.archived)
                        .map(|card| self.board_card(project, active_board, card, editing, cx)),
                );
        }
        let lanes = BoardColumn::ALL
            .into_iter()
            .enumerate()
            .map(|(index, column)| {
                self.board_lane(project, active_board, index, column, editing, cx)
            });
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
        &self,
        project: &Project,
        board: &ProjectBoard,
        index: usize,
        column: BoardColumn,
        editing: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let cards = board
            .cards
            .iter()
            .filter(|c| !c.archived && c.column == column);
        let count = cards.clone().count();
        let heading = format!("{} ({count})", column.label());
        let lane_badge = lane_tone(column, cx);
        let id = project.id.clone();
        let board_id = board.id.clone();
        let add_id = project.id.clone();
        let add_board_id = board.id.clone();
        let highlight = cx.theme().accent;
        v_flex()
            .id(("board-lane", index))
            .test_support()
            .role(Role::Group)
            .aria_label(heading)
            .prefer_width(t.layout.card_min_width)
            .sovra_surface(Surface::Subtle, cx)
            .gap(t.space.small)
            .p(t.space.small)
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(t.space.small)
                    .child(
                        h_flex()
                            .items_center()
                            .gap(t.space.small)
                            .child(
                                div()
                                    .sovra_text(TextRole::SectionTitle, cx)
                                    .child(column.label()),
                            )
                            .child(
                                div()
                                    .px(t.space.small)
                                    .py(t.space.hair)
                                    .rounded(t.radius.pill)
                                    .bg(lane_badge.background)
                                    .sovra_text(TextRole::Caption, cx)
                                    .text_color(lane_badge.foreground)
                                    .child(format!("{count}")),
                            ),
                    )
                    .when(!editing, |row| {
                        row.child(
                            design::button(("board-lane-add", index), "", cx)
                                .xsmall()
                                .ghost()
                                .icon(IconName::Plus)
                                .tooltip(format!("Add card to {}", column.label()))
                                .accessibility_label(format!("Add card to {}", column.label()))
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.write_card_in(
                                        &add_id,
                                        &add_board_id,
                                        column,
                                        None,
                                        window,
                                        cx,
                                    );
                                })),
                        )
                    }),
            )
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
                        if id == drag.project && board_id == drag.board_id {
                            view.change_card(
                                &id,
                                &board_id,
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
            .children(cards.map(|card| self.board_card(project, board, card, editing, cx)))
            .into_any_element()
    }

    fn board_card(
        &self,
        project: &Project,
        board: &ProjectBoard,
        card: &BoardCard,
        editing: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let id = card.id;
        let revision = board.revision;
        let project_id = project.id.clone();
        let board_id = board.id.clone();
        let title = card.title.clone();
        let card_label = format!("Card {id} · {title} · {}", card.column.label());
        let reminder_tone = t.tiles.categories[3];
        let mut item = v_flex()
            .id(("board-card", id))
            .test_support()
            .w_full()
            .min_w_0()
            .sovra_surface(Surface::Matte, cx)
            .p(t.space.small)
            .gap(t.space.small)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_start()
                    .justify_between()
                    .gap(t.space.small)
                    .child(
                        div()
                            .id(("board-card-title", id))
                            .test_support()
                            .role(Role::Note)
                            .aria_label(card_label)
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .when(!editing && !card.archived, |heading| {
                                heading.cursor_grab().on_drag(
                                    DragCard {
                                        project: project.id.clone(),
                                        board_id: board.id.clone(),
                                        revision,
                                        id,
                                        title: title.clone(),
                                    },
                                    |drag, _, _, cx| cx.new(|_| drag.clone()),
                                )
                            })
                            .child(design::paragraph(title.clone())),
                    )
                    .child(
                        div()
                            .px(t.space.snug)
                            .py(t.space.hair)
                            .rounded(t.radius.pill)
                            .bg(t.tiles.neutral.background)
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(t.tiles.neutral.foreground)
                            .child(format!("#{id}")),
                    ),
            )
            .when_some(card.reminder, |item, at| {
                let message = format!("Reminder · {}", reminder_text(at));
                let active_reminder = !card.archived && card.column != BoardColumn::Done;
                let pill_tone = if active_reminder {
                    reminder_tone
                } else {
                    t.tiles.neutral
                };
                item.child(
                    h_flex()
                        .id(("board-reminder-at", id))
                        .test_support()
                        .role(Role::Note)
                        .aria_label(message.clone())
                        .items_center()
                        .gap(t.space.compact)
                        .px(t.space.small)
                        .py(t.space.hair)
                        .rounded(t.radius.pill)
                        .bg(pill_tone.background)
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(pill_tone.foreground)
                        .child(Icon::new(IconName::Bell).xsmall())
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
                let edit_board = board.id.clone();
                actions = actions.child(
                    design::button(("board-edit", id), "Edit", cx)
                        .small()
                        .ghost()
                        .accessibility_label(format!("Edit {title}"))
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.write_card_in(
                                &edit_project,
                                &edit_board,
                                edit.column,
                                Some(edit.clone()),
                                window,
                                cx,
                            );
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
                    let target_board = board.id.clone();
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
                                        &target_board,
                                        revision,
                                        BoardAction::Move { id, column },
                                        cx,
                                    );
                                },
                            )),
                    );
                }
                item = item.child(moves);
                if project.board_count() > 1 {
                    let showing_boards = self.board.moving_card == Some(id);
                    actions = actions.child(
                        design::button(("board-card-move", id), "Move board", cx)
                            .small()
                            .ghost()
                            .selected(showing_boards)
                            .toggled(showing_boards)
                            .accessibility_label(format!("Move {title} to another board"))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.board.moving_card = if view.board.moving_card == Some(id) {
                                    None
                                } else {
                                    Some(id)
                                };
                                cx.notify();
                            })),
                    );
                }
            }
            let (key, label, action) = if card.archived {
                ("board-restore", "Restore", BoardAction::Restore { id })
            } else {
                ("board-archive", "Archive", BoardAction::Archive { id })
            };
            let act_pid = project_id;
            let act_bid = board_id;
            item = item.child(
                actions.child(
                    design::button((key, id), label, cx)
                        .small()
                        .ghost()
                        .accessibility_label(format!("{label} {title}"))
                        .on_click(
                            cx.listener(move |view, click: &gpui_kit::ClickEvent, _, cx| {
                                if click.click_count() == 1 {
                                    view.change_card(
                                        &act_pid,
                                        &act_bid,
                                        revision,
                                        action.clone(),
                                        cx,
                                    );
                                }
                            }),
                        ),
                ),
            );
            if !card.archived && project.board_count() > 1 && self.board.moving_card == Some(id) {
                let mut targets = h_flex()
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .gap(t.space.compact)
                    .p(t.space.compact)
                    .rounded(t.radius.small)
                    .bg(t.tiles.neutral.background)
                    .child(
                        div()
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(t.text_secondary)
                            .child("Send to:"),
                    );
                for (b_idx, dest) in project.boards().enumerate() {
                    if dest.id == board.id {
                        continue;
                    }
                    let dest_tone = board_tone(dest.color_index, cx);
                    let dest_id = dest.id.clone();
                    let dest_name = dest.name.clone();
                    let src_pid = project.id.clone();
                    let src_bid = board.id.clone();
                    let col = card.column;
                    targets = targets.child(
                        design::button(
                            ("board-card-move-target", id * 100 + b_idx as u64),
                            dest_name.clone(),
                            cx,
                        )
                        .xsmall()
                        .accessibility_label(format!("Move {title} to board {dest_name}"))
                        .child(
                            div()
                                .w(t.space.small)
                                .h(t.space.small)
                                .rounded(t.radius.pill)
                                .bg(dest_tone.foreground),
                        )
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.move_card_board(
                                &src_pid,
                                ProjectCommand::MoveCardToBoard {
                                    id: src_pid.clone(),
                                    from_board: src_bid.clone(),
                                    revision,
                                    card_id: id,
                                    to_board: dest_id.clone(),
                                    column: col,
                                },
                                cx,
                            );
                        })),
                    );
                }
                item = item.child(targets);
            }
        }
        item.into_any_element()
    }
}
