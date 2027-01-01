//! The boards of a project and the tasks on them. A project always has a board,
//! and it looks the same with one as with twenty. Every change names the board and
//! the revision the person saw, including a drag that outlives a chat update.
use std::collections::BTreeMap;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Selectable as _,
    button::{Button, ButtonVariants as _},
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
    BOARD_COLOR_COUNT, BoardAction, BoardCard, BoardColumn, MAX_BOARDS, Project, ProjectBoard,
    ProjectCommand, board_name_valid, parse_reminder,
};
use sovra_core::{Command, LocalTime};

use super::home::draft_line;
use super::{
    PageFocus, Panel, PendingDelete, ProjectsView, ROW_PAUSE, caption, fill, menus, parts,
    section_title,
};
use crate::RuntimeClient;
use crate::design::{self, FitsPane as _, SovraStyled as _, Surface, TextRole};
use crate::near_rows::{NearRows, row_key};
use crate::widgets::record_fields::{input, now, textarea};

/// The colours a board can have, in the order the phones use.
const COLOURS: [&str; BOARD_COLOR_COUNT as usize] =
    ["Violet", "Blue", "Green", "Amber", "Pink", "Teal"];

/// The board a change is meant for, as the person saw it.
#[derive(Clone)]
pub(super) struct Place {
    project: String,
    board: String,
    revision: u64,
}

impl Place {
    pub(super) fn of(project: &Project, board: &ProjectBoard) -> Self {
        Self {
            project: project.id.clone(),
            board: board.id.clone(),
            revision: board.revision,
        }
    }
}

#[derive(Default)]
pub(super) struct BoardState {
    /// The board that is looked at in each project. The first one is not in here.
    selected: BTreeMap<String, String>,
    /// The task being written in each project.
    drafts: BTreeMap<String, Draft>,
    /// The board being made, or getting another name or colour.
    form: Option<BoardForm>,
    /// Whether the menu of the board itself is open.
    choices: bool,
    /// Whether the project's page lists every board it has.
    pub(super) all: bool,
    pub(super) archived: bool,
    /// Tasks that were ticked, with the column each came from: a slip that is
    /// taken back puts them there again.
    ticked: BTreeMap<u64, BoardColumn>,
    /// The card whose menu is open.
    menu: Option<u64>,
    /// The card whose menu was opened last.
    menu_of: Option<u64>,
    /// Why a task could not be saved, as it was said last.
    refused: Option<String>,
    /// The card that was ticked or moved last, and when.
    pressed: Option<(u64, std::time::Instant)>,
    /// The cards of each column.
    lanes: [NearRows; BoardColumn::ALL.len()],
    archive: NearRows,
}

struct BoardForm {
    project: String,
    /// The board it changes. A new one has none.
    board: Option<String>,
    /// It was opened from the project's page, and leads back to it.
    from_page: bool,
    /// The name and the colour as they were when it was opened.
    was: (String, u8),
    name: Entity<InputState>,
    colour: u8,
    /// What was asked for, until Sovra has done it.
    saving: Option<SavingBoard>,
    _event: Subscription,
}

struct SavingBoard {
    board: String,
    name: String,
    colour: u8,
    failures: u64,
}

struct Draft {
    original: Option<BoardCard>,
    /// The board and the column a new card goes to.
    board: String,
    column: BoardColumn,
    title: Entity<InputState>,
    details: Entity<TextareaState>,
    reminder: Entity<InputState>,
    saving: Option<Saving>,
    _events: [Subscription; 2],
}

struct Saving {
    board: String,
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
            .is_some_and(|card| !project.all_cards().any(|(_, now)| now == card))
    }

    /// The board its card is on. A card may be moved while it is being written,
    /// and a board deleted: the words then go to the first one.
    fn board<'a>(&self, project: &'a Project) -> &'a ProjectBoard {
        self.original
            .as_ref()
            .and_then(|card| project.find_card(card.id))
            .map(|(board, _)| board)
            .or_else(|| project.board_by_id(&self.board))
            .unwrap_or(&project.board)
    }
}

impl BoardState {
    /// Lets go of what was opened and not changed.
    pub(super) fn drop_unchanged(&mut self, cx: &App) {
        self.drafts.retain(|_, draft| draft.changed(cx));
        let form = self.form.take();
        self.form = form.filter(|form| {
            form.saving.is_some()
                || form.colour != form.was.1
                || form.name.read(cx).value() != form.was.0
        });
    }

    /// The board that is looked at.
    pub(super) fn active<'a>(&self, project: &'a Project) -> &'a ProjectBoard {
        self.selected
            .get(&project.id)
            .and_then(|board| project.board_by_id(board))
            .unwrap_or(&project.board)
    }

    fn select(&mut self, project: &str, board: &str) {
        self.selected.insert(project.to_owned(), board.to_owned());
        self.archived = false;
        self.menu = None;
    }

    /// Puts the board's name and colour away, if they were open in `project`.
    /// Says then whether they were opened from the project's page.
    pub(super) fn close_form(&mut self, project: Option<&str>) -> Option<bool> {
        self.form
            .take_if(|form| Some(form.project.as_str()) == project)
            .map(|form| form.from_page)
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

    pub(super) fn forget_ticks(&mut self) {
        self.ticked.clear();
        self.menu = None;
        self.choices = false;
    }

    /// Keep an unacknowledged draft through navigation, failed saves and
    /// unrelated updates. Only the expected result can clear it.
    pub(super) fn sync(&mut self, project: Option<&Project>, failures: u64) {
        let Some(project) = project else { return };
        if (self.selected.get(&project.id))
            .is_some_and(|board| project.board_by_id(board).is_none())
        {
            self.selected.remove(&project.id);
            self.archived = false;
        }
        let done = self.form.as_mut().is_some_and(|form| {
            let Some(asked) = form.saving.as_ref().filter(|_| form.project == project.id) else {
                return false;
            };
            let there = project
                .board_by_id(&asked.board)
                .is_some_and(|board| board.name == asked.name && board.color_index == asked.colour);
            if !there && failures > asked.failures {
                form.saving = None;
            }
            there
        });
        if done && let Some(asked) = self.form.take().and_then(|form| form.saving) {
            self.select(&project.id, &asked.board);
        }
        if !self.active(project).cards.iter().any(|card| card.archived) {
            self.archived = false;
        }
        let Some(draft) = self.drafts.get_mut(&project.id) else {
            return;
        };
        if let Some(pending) = &draft.saving {
            let board = project.board_by_id(&pending.board);
            let newer = board.is_none_or(|board| board.revision > pending.revision);
            if newer && board.is_some_and(|board| board.cards.contains(&pending.expected)) {
                self.drafts.remove(&project.id);
            } else if newer || failures > pending.failures {
                draft.saving = None;
            }
        }
    }
}

#[derive(Clone)]
struct DragCard {
    from: Place,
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

/// The dot that stands before a board's name. The name always says it, too.
fn dot(colour: u8, cx: &App) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let tones = &t.tiles.categories;
    div()
        .flex_shrink_0()
        .size(t.space.small)
        .rounded(t.radius.pill)
        .bg(tones[usize::from(colour) % tones.len()].foreground)
}

/// One board on the project's page: its name, and what is left on it.
pub(super) fn board_line(
    id: impl Into<gpui_kit::ElementId>,
    board: &ProjectBoard,
    cx: &App,
) -> Button {
    let left = board.left_in_words();
    parts::in_one_line(
        id,
        format!("Open the board {} · {left}", board.name),
        dot(board.color_index, cx),
        board.name.clone().into(),
        Some(div().child(left).into_any_element()),
        false,
        cx,
    )
}

/// The press that makes another board, where the boards end. It rests, and says
/// why, in a project that has as many as it may.
pub(super) fn new_board_line(id: impl Into<gpui_kit::ElementId>, count: usize, cx: &App) -> Button {
    let t = design::tokens(cx);
    let full = count >= MAX_BOARDS;
    let line = parts::in_one_line(
        id,
        if full {
            format!("New board. A project can have up to {MAX_BOARDS}")
        } else {
            "New board".to_owned()
        },
        Icon::new(IconName::Plus)
            .size(t.board.icon)
            .text_color(t.text_secondary),
        "New board".into(),
        full.then(|| {
            div()
                .child(format!("Up to {MAX_BOARDS}"))
                .into_any_element()
        }),
        false,
        cx,
    )
    .text_color(t.text_secondary);
    design::resting(line, full, cx)
}

/// A board to choose, by its name.
pub(super) fn board_choice(
    id: impl Into<gpui_kit::ElementId>,
    board: &ProjectBoard,
    chosen: bool,
    cx: &App,
) -> Button {
    design::button(id, "", cx)
        .ghost()
        .max_w_full()
        .selected(chosen)
        .toggled(chosen)
        .accessibility_label(board.name.clone())
        .child(dot(board.color_index, cx))
        .child(div().min_w_0().truncate().child(board.name.clone()))
}

impl ProjectsView {
    pub(super) fn open_board(&mut self, id: &str, board: &str, cx: &mut Context<Self>) {
        self.board_now(id, cx);
        self.board.form = None;
        self.board.select(id, board);
    }

    /// Asks for the name of another board. Without one it leads back to the page.
    pub(super) fn new_board(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.open_id(cx) else { return };
        let from_page = self.panel != Panel::Board;
        self.board_now(&id, cx);
        self.name_board(true, window, cx);
        if let Some(form) = self.board.form.as_mut() {
            form.from_page = from_page;
        }
    }

    /// Opens the board with an empty card to write, or with the new one that
    /// was being written.
    pub(super) fn new_task(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.open_id(cx) else { return };
        self.board_now(&id, cx);
        self.new_task_in(&id, BoardColumn::ToDo, window, cx);
    }

    fn new_task_in(
        &mut self,
        id: &str,
        column: BoardColumn,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.board.form = None;
        if !self.card_in_the_way(id, None, cx) {
            self.focus = PageFocus::Kept;
            self.write_card(id, None, column, window, cx);
        }
    }

    /// The board with the task that is being written.
    pub(super) fn go_on_with_task(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.open_id(cx) else { return };
        self.board.form = None;
        self.show_draft(&id, cx);
        self.go(Panel::Board, cx);
    }

    fn show_draft(&mut self, id: &str, cx: &App) {
        let board = self.shell.upgrade().and_then(|shell| {
            let project = shell.read(cx).state.projects.opened()?;
            let draft = self.board.drafts.get(id).filter(|_| project.id == id)?;
            Some(draft.board(project).id.clone())
        });
        if let Some(board) = board {
            self.board.select(id, &board);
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
            self.say("Save or cancel the task you are writing first.".into(), cx);
        }
        self.show_draft(id, cx);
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
        let found = self.shell.upgrade().and_then(|shell| {
            let state = &shell.read(cx).state.projects;
            let project = state.opened().filter(|project| project.id == id)?;
            let (board, card) = project.find_card(number)?;
            Some((board.id.clone(), card.clone()))
        });
        self.board_now(id, cx);
        self.board.form = None;
        if self.card_in_the_way(id, Some(number), cx) {
            // It says so, or it is the one that was asked for.
        } else if let Some((board, card)) = found {
            self.board.select(id, &board);
            if card.archived {
                self.board.archived = true;
                self.say("Restore this task before editing it.".into(), cx);
            } else {
                self.focus = PageFocus::Kept;
                let column = card.column;
                self.write_card(id, Some(card), column, window, cx);
            }
        } else {
            self.say(
                "I couldn’t find that task. Choose one on the board.".into(),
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
        at: &Place,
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
        if self.change_card(at, BoardAction::Move { id, column }, cx) && done {
            self.board.ticked.insert(id, from);
        }
    }

    /// The task goes on the board that is looked at, in `column`, unless it has
    /// its place already.
    fn write_card(
        &mut self,
        id: &str,
        original: Option<BoardCard>,
        column: BoardColumn,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(board) = self.shell.upgrade().and_then(|shell| {
            let state = &shell.read(cx).state.projects;
            let project = state.opened().filter(|project| project.id == id)?;
            Some(self.board.active(project).id.clone())
        }) else {
            return;
        };
        if self.board.drafts.contains_key(id) {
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
                board,
                column,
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

    /// Says why a task can't be saved, for as long as the person is with it.
    fn refuse_task(&mut self, why: String, cx: &mut Context<Self>) {
        self.board.refused = Some(why.clone());
        self.say(why, cx);
    }

    /// The person leaves the task. Its words stay, what was said about them goes.
    pub(super) fn leave_task(&mut self, cx: &mut Context<Self>) {
        if let Some(why) = self.board.refused.take() {
            self.unsay(Some(why), cx);
        }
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
            self.refuse_task(
                "The task changed. Press Save as new task to keep both versions.".into(),
                cx,
            );
            return;
        }
        let title = draft.title.read(cx).value().to_string();
        let details = draft.details.read(cx).value().to_string();
        let original = draft.original.as_ref().filter(|_| !save_as_new);
        let existing = original.and_then(|card| card.reminder);
        let typed = draft.reminder.read(cx).value();
        let column = original.map_or(draft.column, |card| card.column);
        let action = if typed.trim() != existing.map(reminder_text).unwrap_or_default() {
            let state = &shell.read(cx).state;
            let reminder = if typed.trim().is_empty() {
                None
            } else {
                match parse_reminder(typed.trim(), state.now(), &state.local_zone_or_utc()) {
                    Ok(at) => Some(at),
                    Err(problem) => {
                        self.scroll.set_offset(gpui_kit::Point::default());
                        self.refuse_task(problem.0, cx);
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
        let board = draft.board(project);
        // Numbers are shared by all boards of the project.
        let next = (project.all_cards().map(|(_, card)| card.id).max()).unwrap_or(0) + 1;
        let expected = match board.preview_with_next_id(&action, next) {
            Ok(card) => card,
            Err(message) => {
                self.refuse_task(message.0, cx);
                return;
            }
        };
        if draft.original.as_ref() == Some(&expected) && !draft.stale(project) {
            self.board.drafts.remove(id);
            cx.notify();
            return;
        }
        let at = Place::of(project, board);
        let failures = shell.read(cx).state.projects.failed_updates;
        if self.change_card(&at, action, cx)
            && let Some(draft) = self.board.drafts.get_mut(id)
        {
            draft.saving = Some(Saving {
                board: at.board,
                revision: at.revision,
                failures,
                expected,
            });
        }
    }

    fn change_card(&mut self, at: &Place, action: BoardAction, cx: &mut Context<Self>) -> bool {
        let command = ProjectCommand::Board {
            id: at.project.clone(),
            board_id: Some(at.board.clone()),
            revision: at.revision,
            action,
        };
        self.ask(&at.project, command, cx)
    }

    /// Sends a change of the open project's tasks. The project's own page ticks
    /// them, too.
    fn ask(&mut self, project: &str, command: ProjectCommand, cx: &mut Context<Self>) -> bool {
        let here = matches!(self.panel, Panel::Board | Panel::Closed);
        if self.open_id(cx).as_deref() != Some(project) || !here {
            return false;
        }
        if cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Projects(command))
            .is_err()
        {
            self.say("Couldn’t update the board. Try again.".into(), cx);
            return false;
        }
        // What was said about the last try is not about this one.
        self.quiet(cx);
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
            "Save as new task"
        } else {
            "Save task"
        };
        let conflict = "This task changed while you were writing. Save your version as a new task, or cancel to keep the other one.";
        let mut place = vec![if draft.original.is_some() {
            "Edit task"
        } else {
            "New task"
        }];
        // A new task has the boards to choose from under this.
        let choose = draft.original.is_none() && project.board_count() > 1;
        if !choose {
            place.push(&draft.board(project).name);
        }
        place.push(draft.column.label());
        v_flex()
            .id("board-editor")
            .test_support()
            .w_full()
            .min_w_0()
            .max_w(t.layout.reading_width)
            .gap(t.space.medium)
            .child(caption("board-editor-place", place.join(" · "), cx))
            .when(stale, |form| {
                form.child(parts::problem("board-conflict", conflict, None, cx))
            })
            .when(choose, |form| {
                form.child(parts::field(
                    "Board",
                    Self::boards_for_a_task(project, &draft.board(project).id, saving, cx),
                    cx,
                ))
            })
            .child(parts::field(
                "Title",
                Input::new(&draft.title)
                    .id("board-title")
                    .aria_label("Task title")
                    .disabled(saving),
                cx,
            ))
            .child(parts::field(
                "Details (optional)",
                div().id("board-details").test_support().w_full().child(
                    Textarea::new(&draft.details)
                        .aria_label("Task details")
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
                                view.quiet(cx);
                                cx.notify();
                            },
                        )),
                        saving,
                        cx,
                    ))),
            )
            .into_any_element()
    }

    /// The boards a new task can go on. The one that is chosen is looked at, too.
    fn boards_for_a_task(
        project: &Project,
        chosen: &str,
        saving: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let boards = project.boards().enumerate().map(|(index, board)| {
            let (id, key) = (project.id.clone(), board.id.clone());
            design::in_sight(
                board_choice(("board-editor-board", index), board, board.id == chosen, cx)
                    .disabled(saving)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if let Some(draft) = view.board.drafts.get_mut(&id) {
                            draft.board.clone_from(&key);
                            view.board.select(&id, &key);
                            cx.notify();
                        }
                    })),
            )
        });
        h_flex()
            .id("board-editor-boards")
            .test_support()
            .role(Role::Group)
            .aria_label("Board for this task")
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap(t.space.hair)
            .children(boards)
            .into_any_element()
    }

    /// Opens the name and the colour of the board that is looked at, or of a new one.
    fn name_board(&mut self, new: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self
            .shell
            .upgrade()
            .and_then(|shell| shell.read(cx).state.projects.opened().cloned())
        else {
            return;
        };
        if new && project.board_count() >= MAX_BOARDS {
            self.say(format!("A project can have up to {MAX_BOARDS} boards."), cx);
            return;
        }
        let board = (!new).then(|| self.board.active(&project));
        let was = board.map_or_else(
            || {
                let next = project.board_count() % COLOURS.len();
                (String::new(), u8::try_from(next).unwrap_or(0))
            },
            |board| (board.name.clone(), board.color_index % BOARD_COLOR_COUNT),
        );
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Design, for example"));
        name.update(cx, |state, cx| {
            fill(state, was.0.clone(), window, cx);
            state.focus(window, cx);
        });
        let event = cx.subscribe_in(
            &name,
            window,
            |view: &mut Self, _, event: &InputEvent, _, cx| match event {
                InputEvent::PressEnter { .. } if view.panel == Panel::Board => view.save_board(cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            },
        );
        self.board.choices = false;
        self.board.form = Some(BoardForm {
            board: board.map(|board| board.id.clone()),
            from_page: false,
            project: project.id,
            colour: was.1,
            was,
            name,
            saving: None,
            _event: event,
        });
        self.focus = PageFocus::Kept;
        self.scroll.set_offset(gpui_kit::Point::default());
        cx.notify();
    }

    /// Asks for the new board, or the new name. The words stay until it is done,
    /// so that a name that is taken can be changed.
    fn save_board(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self
            .board
            .form
            .as_ref()
            .filter(|form| form.saving.is_none())
        else {
            return;
        };
        let (name, colour) = match board_name_valid(&form.name.read(cx).value()) {
            Ok(name) => (name, form.colour),
            Err(problem) => {
                self.say(problem.0, cx);
                return;
            }
        };
        if form.board.is_some() && (&name, colour) == (&form.was.0, form.was.1) {
            self.board.form = None;
            self.focus = PageFocus::Wanted;
            self.quiet(cx);
            cx.notify();
            return;
        }
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let (project, id) = (form.project.clone(), form.project.clone());
        let (board, command) = if let Some(board) = form.board.clone() {
            let command = ProjectCommand::RenameBoard {
                id,
                board_id: board.clone(),
                name: name.clone(),
                color_index: colour,
            };
            (board, command)
        } else {
            let Some(board) = (shell.read(cx).state.projects.opened())
                .filter(|open| open.id == project)
                .map(|open| open.fresh_board_id(now()))
            else {
                return;
            };
            let command = ProjectCommand::CreateBoard {
                id,
                board_id: board.clone(),
                name: name.clone(),
                color_index: colour,
            };
            (board, command)
        };
        let failures = shell.read(cx).state.projects.failed_updates;
        if self.ask(&project, command, cx)
            && let Some(form) = self.board.form.as_mut()
        {
            form.saving = Some(SavingBoard {
                board,
                name,
                colour,
                failures,
            });
        }
    }

    fn board_form(form: &BoardForm, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let saving = form.saving.is_some();
        let (title, save) = if form.board.is_some() {
            ("Name and colour", "Save changes")
        } else {
            ("New board", "Create board")
        };
        let back = design::quiet_icon_button("board-form-back", IconName::ChevronLeft, "Back", cx)
            .on_click(cx.listener(|view, _, _, cx| view.step_back(cx)));
        let colours = COLOURS.into_iter().zip(0u8..).map(|(name, colour)| {
            let chosen = form.colour == colour;
            design::in_sight(
                design::button(("board-colour", usize::from(colour)), "", cx)
                    .ghost()
                    .selected(chosen)
                    .toggled(chosen)
                    .disabled(saving)
                    .accessibility_label(name)
                    .child(dot(colour, cx))
                    .child(name)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if let Some(form) = view.board.form.as_mut() {
                            form.colour = colour;
                            cx.notify();
                        }
                    })),
            )
        });
        v_flex()
            .id("board-form")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .child(parts::panel_head(
                back,
                "board-form-heading",
                title,
                Vec::new(),
                cx,
            ))
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .max_w(t.layout.reading_width)
                    .gap(t.space.medium)
                    .child(parts::field(
                        "Name",
                        Input::new(&form.name)
                            .id("board-name")
                            .aria_label("Board name")
                            .disabled(saving),
                        cx,
                    ))
                    .child(parts::field(
                        "Colour",
                        h_flex()
                            .id("board-colours")
                            .test_support()
                            .role(Role::Group)
                            .aria_label("Colour of the board")
                            .w_full()
                            .flex_wrap()
                            .gap(t.space.hair)
                            .children(colours),
                        cx,
                    ))
                    .child(
                        h_flex()
                            .w_full()
                            .flex_wrap()
                            .gap(t.space.small)
                            .child(design::in_sight(design::resting(
                                design::action_button(
                                    "board-form-save",
                                    if saving { "Saving…" } else { save },
                                    cx,
                                )
                                .on_click(cx.listener(|view, _, _, cx| view.save_board(cx))),
                                saving || form.name.read(cx).value().trim().is_empty(),
                                cx,
                            )))
                            .child(design::in_sight(
                                design::calm_button("board-form-cancel", "Cancel", cx)
                                    .on_click(cx.listener(|view, _, _, cx| view.step_back(cx))),
                            )),
                    ),
            )
            .into_any_element()
    }

    /// The boards by name, with the way to another one where they end.
    fn board_switcher(project: &Project, active: &ProjectBoard, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let full = project.board_count() >= MAX_BOARDS;
        let tabs = project.boards().enumerate().map(|(index, board)| {
            let count = board.left();
            let (id, key) = (project.id.clone(), board.id.clone());
            design::in_sight(
                board_choice(("board-tab", index), board, board.id == active.id, cx)
                    .accessibility_label(format!("{}, {}", board.name, board.left_in_words()))
                    .when(count > 0, |tab| {
                        tab.child(
                            div()
                                .flex_shrink_0()
                                .text_color(t.text_secondary)
                                .child(count.to_string()),
                        )
                    })
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.leave_task(cx);
                        view.board.select(&id, &key);
                        cx.notify();
                    })),
            )
        });
        h_flex()
            .id("board-switcher")
            .test_support()
            .role(Role::Group)
            .aria_label("Boards in this project")
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.hair)
            .children(tabs)
            .child(design::in_sight(design::resting(
                design::button("board-new", "New board", cx)
                    .ghost()
                    .icon(IconName::Plus)
                    .text_color(t.text_secondary)
                    .when(full, |button| {
                        button.accessibility_label(format!(
                            "New board. A project can have up to {MAX_BOARDS}"
                        ))
                    })
                    .tooltip(if full {
                        format!("A project can have up to {MAX_BOARDS} boards")
                    } else {
                        "Keep some tasks apart from the others".to_owned()
                    })
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.new_board(window, cx);
                    })),
                full,
                cx,
            )))
            .into_any_element()
    }

    /// **•••** beside **Add task**: what is done to a board once in a while.
    fn board_choices(&self, board: &ProjectBoard, cx: &Context<Self>) -> AnyElement {
        let view = cx.entity().downgrade();
        Popover::new("board-choices-menu")
            .anchor(gpui_kit::Anchor::TopRight)
            .open(self.board.choices)
            .on_open_change(cx.listener(|view, open: &bool, _, cx| {
                if *open {
                    view.menu_scroll.set_offset(gpui_kit::Point::default());
                } else if view.board.choices {
                    view.menu_closed = Some(view.board_focus.clone());
                }
                view.board.choices = *open;
                cx.notify();
            }))
            .trigger(
                design::quiet_icon_button(
                    "board-choices",
                    IconName::Ellipsis,
                    format!("More for the board {}", board.name),
                    cx,
                )
                .toggled(self.board.choices)
                .track_focus(&self.board_focus)
                .tooltip("Name, colour, or delete this board"),
            )
            .content(move |_, _, cx| {
                let items = view
                    .update(cx, |view, cx| view.board_choice_items(cx))
                    .unwrap_or_else(|_| div().into_any_element());
                parts::floating("board-choices-popup", items)
            })
            .into_any_element()
    }

    fn board_choice_items(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(project) = self
            .shell
            .upgrade()
            .and_then(|shell| shell.read(cx).state.projects.opened().cloned())
        else {
            return div().into_any_element();
        };
        let t = design::tokens(cx);
        let board = self.board.active(&project);
        let several = project.board_count() > 1;
        let (id, key) = (project.id.clone(), board.id.clone());
        let pending = format!("project-board:{id}:{key}");
        let armed = PendingDelete::is(cx, &pending);
        let delete = match (armed, board.cards.len()) {
            (false, _) => "Delete this board".to_owned(),
            (true, 0) => "Delete this board?".to_owned(),
            (true, 1) => "Delete it and its task?".to_owned(),
            (true, count) => format!("Delete it and its {count} tasks?"),
        };
        self.sheet(
            "board-choices-sheet",
            format!("More for {}", board.name).into(),
            cx,
        )
        .child(design::in_sight(
            menus::item("board-rename", IconName::Pencil, "Name and colour", cx)
                .on_click(cx.listener(|view, _, window, cx| view.name_board(false, window, cx))),
        ))
        .when(several, |menu| {
            menu.child(design::in_sight(
                menus::item("board-delete", IconName::Trash, delete, cx)
                    .tooltip("Its tasks go with it. This can’t be undone.")
                    .when(armed, |button| {
                        button
                            .text_color(t.board.failed)
                            .bg(t.board.failed_soft)
                            .font_weight(FontWeight::MEDIUM)
                    })
                    .on_click(cx.listener(move |view, _, _, cx| {
                        let sure = view
                            .shell
                            .update(cx, |shell, cx| shell.confirm_delete(pending.clone(), cx));
                        if sure.unwrap_or_default() {
                            view.board.choices = false;
                            let command = ProjectCommand::DeleteBoard {
                                id: id.clone(),
                                board_id: key.clone(),
                            };
                            view.ask(&id, command, cx);
                        }
                        cx.notify();
                    })),
            ))
        })
        .map(|menu| design::follows_keyboard(&self.menu_scroll, menu))
        .into_any_element()
    }

    pub(super) fn board_panel(&self, project: &Project, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let form = self.board.form.as_ref();
        if let Some(form) = form.filter(|form| form.project == project.id) {
            return Self::board_form(form, cx);
        }
        let active = self.board.active(project);
        // A task being written on another board has a line that leads to it.
        let (draft, elsewhere) = match self.board.drafts.get(&project.id) {
            Some(draft) if draft.board(project).id == active.id => (Some(draft), None),
            Some(_) => (None, self.board.draft_name(&project.id, cx)),
            None => (None, None),
        };
        let archived = active.cards.iter().filter(|c| c.archived).count();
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
                    design::calm_button("board-add", "Add task", cx)
                        .icon(IconName::Plus)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.new_task_in(&id, BoardColumn::ToDo, window, cx);
                        })),
                )
                .into_any_element(),
            );
            actions.push(self.board_choices(active, cx));
        }
        let mut board = v_flex()
            .id("project-board-panel")
            .test_support()
            .role(Role::Group)
            .aria_label(format!("Boards of {}", project.name))
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .child(parts::panel_head(
                Self::back(cx),
                "board-heading",
                "Boards",
                actions,
                cx,
            ))
            .child(Self::board_switcher(project, active, cx))
            .children(elsewhere.map(|name| {
                parts::row(cx).child(design::in_sight(
                    draft_line("board-draft", name, cx)
                        .on_click(cx.listener(|view, _, _, cx| view.go_on_with_task(cx))),
                ))
            }));
        if let Some(draft) = draft {
            board = board.child(Self::card_editor(project, draft, cx));
        } else {
            board = board.child(caption("board-help", help(active), cx));
        }
        let editing = draft.is_some();
        if self.board.archived && !editing {
            board = board
                .child(section_title("board-archive-heading", "Archived tasks", cx))
                .child(self.cards(
                    &self.board.archive,
                    project,
                    active,
                    |card| card.archived,
                    editing,
                    cx,
                ));
        }
        let lanes = BoardColumn::ALL
            .into_iter()
            .enumerate()
            .map(|(index, column)| self.board_lane(project, active, index, column, editing, cx));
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
        let count = cards.count();
        let (id, key, add_id) = (project.id.clone(), board.id.clone(), project.id.clone());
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
                    .min_h(t.layout.compact_control_height)
                    .items_center()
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
                            .flex_1()
                            .sovra_text(TextRole::Detail, cx)
                            .text_color(t.text_secondary)
                            .child(count.to_string()),
                    )
                    .when(!editing, |head| {
                        head.child(design::in_sight(
                            design::quiet_icon_button(
                                ("board-lane-add", index),
                                IconName::Plus,
                                format!("Add a task to {}", column.label()),
                                cx,
                            )
                            .tooltip(format!("Add a task to {}", column.label()))
                            .on_click(cx.listener(
                                move |view, _, window, cx| {
                                    view.new_task_in(&add_id, column, window, cx);
                                },
                            )),
                        ))
                    }),
            )
            .when(count == 0, |lane| {
                lane.child(
                    div()
                        .py(t.space.small)
                        .sovra_text(TextRole::Detail, cx)
                        .text_color(t.text_secondary)
                        .child("No tasks here"),
                )
            })
            .when(!editing, |lane| {
                lane.drag_over::<DragCard>(move |style, _, _, _| style.bg(highlight))
                    .on_drop(cx.listener(move |view, drag: &DragCard, _, cx| {
                        if id == drag.from.project && key == drag.from.board {
                            let action = BoardAction::Move {
                                id: drag.id,
                                column,
                            };
                            view.change_card(&drag.from, action, cx);
                        }
                    }))
            })
            .when(count > 0, |lane| {
                lane.child(self.cards(
                    &self.board.lanes[index],
                    project,
                    board,
                    |card| !card.archived && card.column == column,
                    editing,
                    cx,
                ))
            })
            .into_any_element()
    }

    /// The cards of `board` that `belong` below each other.
    fn cards(
        &self,
        rows: &NearRows,
        project: &Project,
        board: &ProjectBoard,
        belong: impl Fn(&BoardCard) -> bool,
        editing: bool,
        cx: &Context<Self>,
    ) -> gpui_kit::Div {
        let cards: Vec<_> = board.cards.iter().filter(|card| belong(card)).collect();
        let key = |card: &BoardCard| {
            row_key((
                (&project.id, &board.id, card.id, editing),
                (&card.title, &card.details, card.reminder.is_some()),
            ))
        };
        let keys: Vec<_> = cards.iter().map(|card| key(card)).collect();
        // The keyboard goes back to the button of a menu that closes.
        let with_menu = (cards.iter())
            .find(|card| self.board.menu_of == Some(card.id))
            .map(|card| key(card));
        rows.list(&keys, self.page(with_menu, cx), cx, |index| {
            self.board_card(project, board, cards[index], editing, cx)
        })
        .gap(design::tokens(cx).space.small)
    }

    /// One card: a box that finishes it, its words, which open it, and a menu
    /// with what else can be done.
    fn board_card(
        &self,
        project: &Project,
        board: &ProjectBoard,
        card: &BoardCard,
        editing: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        #[cfg(test)]
        crate::page_costs::built("card");
        let t = design::tokens(cx);
        let id = card.id;
        let at = Place::of(project, board);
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
                .line_clamp(3)
                .child(words)
        };
        let name = div()
            .id(("board-card-title", id))
            .test_support()
            .aria_label(format!("Task {id} · {title} · {}", card.column.label()))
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
                        from: at.clone(),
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
            .children(card.reminder.map(|at| {
                quiet(
                    "board-reminder-at",
                    format!("Reminder {}", reminder_text(at)),
                )
            }))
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
            let (at, from) = (at.clone(), card.column);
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
                                view.tick(&at, id, from, *on, cx);
                            })),
                    ),
            ));
        }
        // What a chat calls it: "Move task #3 to Done".
        item = item.child(words).child(
            div()
                .flex_shrink_0()
                .pt(t.space.hair)
                .sovra_text(TextRole::Detail, cx)
                .text_color(t.text_secondary)
                .child(format!("#{id}")),
        );
        if !editing {
            item = item.child(if card.archived {
                Self::card_action(at, "board-restore", "Restore", card, cx)
            } else {
                self.card_menu(project, card, cx)
            });
        }
        item.into_any_element()
    }

    /// **Restore** on a card that was put away. It has nothing else.
    fn card_action(
        at: Place,
        key: &'static str,
        words: &'static str,
        card: &BoardCard,
        cx: &Context<Self>,
    ) -> AnyElement {
        let id = card.id;
        design::in_sight(
            design::text_button((key, id), words, cx)
                .mx_0()
                .flex_shrink_0()
                .accessibility_label(format!("{words} {}", card.title))
                .on_click(cx.listener(move |view, click: &ClickEvent, _, cx| {
                    // A second click can land on the card sliding into this place.
                    if click.click_count() == 1 {
                        view.change_card(&at, BoardAction::Restore { id }, cx);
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
                    view.menu_scroll.set_offset(gpui_kit::Point::default());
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
            let (board, card) = project.find_card(id)?;
            let others = project.boards().filter(|other| other.id != board.id);
            Some((
                Place::of(project, board),
                card.clone(),
                others.cloned().collect::<Vec<_>>(),
            ))
        });
        let Some((at, card, others)) = found else {
            return div().into_any_element();
        };
        let row = |button: Button| {
            button
                .px(t.space.small)
                .min_h(t.layout.compact_control_height)
                .font_weight(FontWeight::NORMAL)
        };
        let press = |key: &'static str, words: String, spoken: String, action: BoardAction| {
            let at = at.clone();
            design::in_sight(
                row(design::menu_row((key, id), None, words, cx))
                    .accessibility_label(spoken)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.board.menu = None;
                        view.pressed_twice(id, cx);
                        view.change_card(&at, action.clone(), cx);
                        cx.notify();
                    })),
            )
        };
        let edit_project = project.to_owned();
        let title = &card.title;
        let moves = BoardColumn::ALL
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
            });
        let boards = others.iter().enumerate().map(|(index, board)| {
            let (at, to, column) = (at.clone(), board.id.clone(), card.column);
            design::in_sight(
                row(design::button(("board-card-to", index), "", cx)
                    .ghost()
                    .w_full())
                .accessibility_label(format!("Move {title} to the board {}", board.name))
                .child(
                    design::row_line(cx)
                        .child(dot(board.color_index, cx))
                        .child(div().min_w_0().truncate().child(board.name.clone())),
                )
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.board.menu = None;
                    view.pressed_twice(id, cx);
                    let command = ProjectCommand::MoveCardToBoard {
                        id: at.project.clone(),
                        from_board: at.board.clone(),
                        revision: at.revision,
                        card_id: id,
                        to_board: to.clone(),
                        column,
                    };
                    view.ask(&at.project, command, cx);
                    cx.notify();
                })),
            )
        });
        self.sheet("board-card-menu", format!("More for {title}").into(), cx)
            .child(design::in_sight(
                row(design::menu_row(("board-edit", id), None, "Edit", cx))
                    .accessibility_label(format!("Edit {title}"))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.board.menu = None;
                        view.open_card(&edit_project, id, window, cx);
                    })),
            ))
            .children(moves)
            .child(press(
                "board-archive",
                "Archive".to_owned(),
                format!("Archive {title}"),
                BoardAction::Archive { id },
            ))
            .child(div().px(t.space.small).child(caption(
                "board-archive-note",
                "Archived tasks can be brought back.",
                cx,
            )))
            .when(!others.is_empty(), |menu| {
                menu.child(div().px(t.space.small).pt(t.space.small).child(caption(
                    "board-card-boards",
                    "Move to another board",
                    cx,
                )))
                .children(boards)
            })
            .map(|menu| design::follows_keyboard(&self.menu_scroll, menu))
            .into_any_element()
    }
}

/// How far the board is, and what a person can say about it in the chat.
fn help(board: &ProjectBoard) -> String {
    let cards = || board.cards.iter().filter(|card| !card.archived);
    let Some(first) = cards().next() else {
        return format!(
            "No tasks yet. Press Add task, or type “Add task to {}: Pick tiles” in the chat.",
            board.name
        );
    };
    let done = cards()
        .filter(|card| card.column == BoardColumn::Done)
        .count();
    let target = if first.column == BoardColumn::Done {
        "To do"
    } else {
        "Done"
    };
    format!(
        "{done} of {} done. In the chat, try “Move task #{} to {target}”.",
        cards().count(),
        first.id
    )
}
