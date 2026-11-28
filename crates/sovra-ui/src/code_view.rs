//! Native project sessions and durable drafts. Domain state belongs to the shell.

use std::collections::BTreeMap;

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _,
    button::ButtonVariants as _,
    h_flex,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    searchable_list::SearchableVec,
    select::{Select, SelectEvent},
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Entity, InteractiveElement as _,
    IntoElement, KeyBinding, ListAlignment, ListState, ParentElement as _, Render, Role,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, TestSupportExt as _,
    WeakEntity, Window, div, list,
};
use sovra_core::{
    Command, NavTab,
    code::{
        CodeCommand, CodeEvent, CodeModelChoice, CodeSessionSummary, CodeState, PermissionMode,
    },
    models::ModelKey,
};

use crate::{
    RuntimeClient, Shell,
    design::{self, SovraStyled as _, Surface, TextRole},
    widgets::select::{Choice, Selector, selector},
};

gpui_kit::actions!(code_workspace, [OpenProject, ToggleSessions, ClosePanel]);

pub(crate) fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-shift-o"
            } else {
                "ctrl-shift-o"
            },
            OpenProject,
            Some("CodeWorkspace"),
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-shift-j"
            } else {
                "ctrl-shift-j"
            },
            ToggleSessions,
            Some("CodeWorkspace"),
        ),
        KeyBinding::new("escape", ClosePanel, Some("CodeWorkspace")),
    ]);
}

struct Draft {
    input: Entity<TextareaState>,
    _events: Subscription,
}

#[derive(Clone)]
struct SessionRow {
    id: String,
    title: String,
    folder: String,
    archived: bool,
}

struct Snapshot {
    active: Option<CodeSessionSummary>,
    rows: Vec<SessionRow>,
    files: Vec<String>,
    sandboxed: bool,
    loaded: bool,
    error: Option<String>,
    draft_error: Option<String>,
}

#[derive(Default)]
struct OpenPanels {
    sessions: bool,
    instructions: bool,
    rename: bool,
}

struct ControlRefresh {
    models: bool,
    selection: bool,
}

pub(crate) struct CodeView {
    shell: WeakEntity<Shell>,
    width_class: design::WidthClass,
    panels: OpenPanels,
    archived: bool,
    pending: Option<CodeCommand>,
    retry: Option<CodeCommand>,
    notice: Option<String>,
    picker: Option<Task<()>>,
    picking: bool,
    search: Entity<InputState>,
    title: Entity<InputState>,
    mode: Entity<Selector>,
    model: Entity<Selector>,
    choices: Vec<CodeModelChoice>,
    refresh: ControlRefresh,
    selected: Option<String>,
    drafts: BTreeMap<String, Draft>,
    session_list: ListState,
    shown_sessions: Vec<String>,
    _subscriptions: Vec<Subscription>,
}

impl CodeView {
    pub(crate) fn new(
        shell: WeakEntity<Shell>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Find a session…"));
        let title = cx.new(|cx| InputState::new(window, cx).placeholder("Session name"));
        let mode = selector(Vec::new(), window, cx);
        let model = selector(Vec::new(), window, cx);
        let subscriptions = vec![
            cx.subscribe(&search, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe_in(&title, window, |view, _, event, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    view.rename(cx);
                }
            }),
            cx.subscribe(&mode, |view, _, event, cx| {
                let SelectEvent::Confirm(value) = event;
                if let Some(mode) = PermissionMode::ALL
                    .into_iter()
                    .find(|mode| Some(mode.label()) == value.as_deref())
                    && let Some(session) = view.active(cx)
                {
                    view.send(
                        CodeCommand::SetMode {
                            session_id: session.id,
                            mode,
                        },
                        cx,
                    );
                }
            }),
            cx.subscribe(&model, |view, _, event, cx| {
                let SelectEvent::Confirm(Some(value)) = event else {
                    return;
                };
                let model = view
                    .choices
                    .iter()
                    .find(|choice| model_value(&choice.key) == *value)
                    .map(|choice| choice.key.clone());
                if value != "default" && model.is_none() {
                    return;
                }
                if let Some(session) = view.active(cx) {
                    view.send(
                        CodeCommand::SetModel {
                            session_id: session.id,
                            model,
                        },
                        cx,
                    );
                }
            }),
        ];
        Self {
            shell,
            width_class: design::WidthClass::Compact,
            panels: OpenPanels::default(),
            archived: false,
            pending: None,
            retry: None,
            notice: None,
            picker: None,
            picking: false,
            search,
            title,
            mode,
            model,
            choices: Vec::new(),
            refresh: ControlRefresh {
                models: true,
                selection: true,
            },
            selected: None,
            drafts: BTreeMap::new(),
            // The list only measures rows inside its overdraw and cannot scroll past
            // measured rows: with none, a header that exactly fills a short pane hides
            // every session below it.
            session_list: ListState::new(
                1,
                ListAlignment::Top,
                design::tokens(cx)
                    .layout
                    .list_row_min_height
                    .to_pixels(window.rem_size()),
            ),
            shown_sessions: Vec::new(),
            _subscriptions: subscriptions,
        }
    }

    fn active(&self, cx: &App) -> Option<CodeSessionSummary> {
        self.shell
            .upgrade()?
            .read(cx)
            .state
            .code
            .active_session()
            .cloned()
    }

    fn snapshot(&self, cx: &App) -> Snapshot {
        let shell = self
            .shell
            .upgrade()
            .expect("Code view is owned by the live shell");
        let state = &shell.read(cx).state.code;
        let active = state.active_session().cloned();
        Snapshot {
            files: active
                .as_ref()
                .and_then(|s| state.instructions.get(&s.id))
                .map(|files| files.iter().map(|f| f.path.clone()).collect())
                .unwrap_or_default(),
            draft_error: active
                .as_ref()
                .and_then(|s| state.draft_errors.get(&s.id))
                .cloned(),
            active,
            rows: state
                .sessions
                .iter()
                .map(|s| SessionRow {
                    id: s.id.clone(),
                    title: s.title.clone(),
                    folder: s.folder.clone(),
                    archived: s.archived,
                })
                .collect(),
            sandboxed: state.sandboxed,
            loaded: state.loaded,
            error: state.error.clone(),
        }
    }

    pub(crate) fn load(&mut self, cx: &mut Context<Self>) {
        if self.pending.is_none() {
            self.send(CodeCommand::Load, cx);
        }
    }

    pub(crate) fn models_changed(&mut self, cx: &mut Context<Self>) {
        self.refresh.models = true;
        cx.notify();
    }

    /// Called after the shell folds the event. This observes form acknowledgements;
    /// it never maintains a second copy of the domain model.
    pub(crate) fn observed(
        &mut self,
        event: &CodeEvent,
        state: &CodeState,
        cx: &mut Context<Self>,
    ) {
        if self
            .pending
            .as_ref()
            .is_some_and(|pending| acknowledges(pending, event))
        {
            self.pending = None;
            if !matches!(event, CodeEvent::Error(_)) {
                self.retry = None;
            }
        }
        match event {
            CodeEvent::Loaded { .. } => {
                self.refresh.selection = true;
                if let Some(id) = &state.active {
                    self.send(
                        CodeCommand::Resume {
                            session_id: id.clone(),
                        },
                        cx,
                    );
                }
            }
            CodeEvent::Opened(_) => {
                self.panels.sessions = false;
                self.panels.rename = false;
                self.refresh.selection = true;
            }
            CodeEvent::Archived { .. } => {
                if let Some(id) = &state.active {
                    self.send(
                        CodeCommand::Resume {
                            session_id: id.clone(),
                        },
                        cx,
                    );
                }
            }
            CodeEvent::Renamed { .. } => self.panels.rename = false,
            CodeEvent::ModeChanged { .. }
            | CodeEvent::ModelChanged { .. }
            | CodeEvent::Error(_) => self.refresh.selection = true,
            CodeEvent::InstructionsLoaded { .. }
            | CodeEvent::DraftSaved { .. }
            | CodeEvent::DraftFailed { .. } => {}
        }
        cx.notify();
    }

    fn send(&mut self, command: CodeCommand, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        self.notice = None;
        self.retry = Some(command.clone());
        match cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Code(command.clone()))
        {
            Ok(()) => self.pending = Some(command),
            Err(error) => self.notice = Some(error.to_string()),
        }
        cx.notify();
    }

    fn choose_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picking || self.pending.is_some() {
            return;
        }
        let selection = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open project".into()),
        });
        self.picking = true;
        self.picker = Some(cx.spawn_in(window, async move |this, cx| {
            let result = selection.await;
            let _ = this.update_in(cx, |view, _, cx| {
                view.picking = false;
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.first() {
                            if let Some(folder) = path.to_str() {
                                view.send(
                                    CodeCommand::Open {
                                        folder: folder.to_owned(),
                                    },
                                    cx,
                                );
                            } else {
                                view.notice =
                                    Some("The project folder name must be valid UTF-8.".into());
                            }
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => {
                        view.notice = Some(
                            "The folder picker could not open. Try Open project again.".into(),
                        );
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn rename(&mut self, cx: &mut Context<Self>) {
        if let Some(session) = self.active(cx) {
            self.send(
                CodeCommand::Rename {
                    session_id: session.id,
                    title: self.title.read(cx).value().to_string(),
                },
                cx,
            );
        }
    }

    fn sync_controls(&mut self, snapshot: &Snapshot, window: &mut Window, cx: &mut Context<Self>) {
        if self.refresh.models {
            self.choices = self
                .shell
                .upgrade()
                .map(|s| s.read(cx).code_model_choices(cx))
                .unwrap_or_default();
            self.refresh.models = false;
            self.refresh.selection = true;
        }
        let selected = snapshot.active.as_ref().map(|s| s.id.clone());
        if selected != self.selected {
            self.selected = selected;
            self.refresh.selection = true;
            self.panels.rename = false;
        }
        if !self.refresh.selection {
            return;
        }
        self.refresh.selection = false;
        let modes: Vec<_> = PermissionMode::ALL
            .into_iter()
            .filter(|mode| mode.available(snapshot.sandboxed))
            .map(|mode| Choice::new(mode.label(), mode.label()))
            .collect();
        self.mode.update(cx, |select, cx| {
            select.set_items(SearchableVec::new(modes), window, cx);
            if let Some(session) = &snapshot.active {
                select.set_selected_value(&session.mode.label().to_owned(), window, cx);
            }
        });
        let mut choices = vec![Choice::new("default", "Use the chat model")];
        choices.extend(self.choices.iter().map(|choice| {
            Choice::new(
                &model_value(&choice.key),
                &format!(
                    "{} · {} · {}",
                    choice.name,
                    choice.connection,
                    if choice.tools {
                        "Tools"
                    } else {
                        "Tool support unconfirmed"
                    }
                ),
            )
        }));
        if let Some(key) = snapshot.active.as_ref().and_then(|s| s.model.as_ref())
            && !self.choices.iter().any(|choice| &choice.key == key)
        {
            choices.push(Choice::new(
                &model_value(key),
                &format!("{} · unavailable", key.model_id),
            ));
        }
        self.model.update(cx, |select, cx| {
            select.set_items(SearchableVec::new(choices), window, cx);
            let value = snapshot
                .active
                .as_ref()
                .and_then(|s| s.model.as_ref())
                .map_or_else(|| "default".into(), model_value);
            select.set_selected_value(&value, window, cx);
        });
    }

    fn draft(
        &mut self,
        session: &CodeSessionSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextareaState> {
        if let Some(draft) = self.drafts.get(&session.id) {
            return draft.input.clone();
        }
        let input = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx)
                .placeholder("Describe the change you want to make…")
                .auto_grow(3, 10);
            state.set_value(session.draft.clone(), window, cx);
            state
        });
        let session_id = session.id.clone();
        let mut sent = session.draft.clone();
        let events = cx.subscribe(&input, move |view, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let draft = input.read(cx).value().to_string();
                // One edit can raise several change events; save each text once.
                if draft == sent {
                    return;
                }
                sent.clone_from(&draft);
                if let Err(error) =
                    cx.global::<RuntimeClient>()
                        .0
                        .send(Command::Code(CodeCommand::SaveDraft {
                            session_id: session_id.clone(),
                            draft,
                        }))
                {
                    view.notice = Some(error.to_string());
                }
                cx.notify();
            }
        });
        self.drafts.insert(
            session.id.clone(),
            Draft {
                input: input.clone(),
                _events: events,
            },
        );
        input
    }

    fn sessions(&mut self, snapshot: &Snapshot, cx: &mut Context<Self>) -> AnyElement {
        let query = self.search.read(cx).value().to_lowercase();
        let rows: Vec<_> = snapshot
            .rows
            .iter()
            .filter(|row| {
                row.archived == self.archived
                    && format!("{} {}", row.title, row.folder)
                        .to_lowercase()
                        .contains(&query)
            })
            .cloned()
            .collect();
        let ids: Vec<_> = rows.iter().map(|row| row.id.clone()).collect();
        if ids != self.shown_sessions {
            self.session_list.reset(rows.len() + 1);
            self.shown_sessions = ids;
        }
        let active = snapshot.active.as_ref().map(|session| session.id.clone());
        div()
            .id("code-session-list")
            .test_support()
            .size_full()
            .min_w_0()
            .min_h_0()
            .sovra_surface(Surface::Chrome, cx)
            .overflow_hidden()
            .child(
                list(
                    self.session_list.clone(),
                    cx.processor(move |view, index, _, cx| {
                        if index == 0 {
                            view.session_header(rows.is_empty(), cx)
                        } else if let Some(row) = rows.get(index - 1) {
                            view.session_row(row, active.as_deref() == Some(&row.id), cx)
                        } else {
                            div().into_any_element()
                        }
                    }),
                )
                .size_full(),
            )
            .into_any_element()
    }

    fn session_header(&self, empty: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let mut header = v_flex()
            .w_full()
            .min_w_0()
            .min_h_0()
            .gap(t.space.small)
            .p(t.space.medium)
            .sovra_surface(Surface::Chrome, cx)
            .child(
                h_flex()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .sovra_text(TextRole::SectionTitle, cx)
                            .child("Sessions"),
                    )
                    .child(
                        design::button("code-close-sessions", "Close", cx)
                            .ghost()
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.panels.sessions = false;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                Input::new(&self.search)
                    .id("code-session-search")
                    .aria_label("Find a Code session")
                    .w_full(),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(t.space.compact)
                    .child(
                        design::button("code-recent", "Recent", cx)
                            .ghost()
                            .selected(!self.archived)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.archived = false;
                                cx.notify();
                            })),
                    )
                    .child(
                        design::button("code-archived", "Archived", cx)
                            .ghost()
                            .selected(self.archived)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.archived = true;
                                cx.notify();
                            })),
                    ),
            );

        if empty {
            header = header.child(
                div()
                    .whitespace_normal()
                    .sovra_text(TextRole::Caption, cx)
                    .child(if self.search.read(cx).value().is_empty() {
                        "No sessions here yet."
                    } else {
                        "No matching sessions."
                    }),
            );
        }
        header.into_any_element()
    }

    fn session_row(&self, row: &SessionRow, active: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let id = row.id.clone();
        div()
            .w_full()
            .min_w_0()
            .px(t.space.medium)
            .pb(t.space.compact)
            .child(
                design::button(format!("code-session-{id}"), "", cx)
                    .ghost()
                    .selected(active)
                    .w_full()
                    .h_auto()
                    .min_h(t.layout.control_height)
                    .py(t.space.compact)
                    .accessibility_label(format!(
                        "{} {}",
                        if row.archived { "Restore" } else { "Resume" },
                        row.title
                    ))
                    .disabled(self.pending.is_some())
                    .child(
                        v_flex()
                            .min_w_0()
                            .w_full()
                            .items_start()
                            .gap(t.space.hair)
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .truncate()
                                    .sovra_text(TextRole::Body, cx)
                                    .child(row.title.clone()),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .truncate()
                                    .sovra_text(TextRole::Caption, cx)
                                    .text_color(t.text_secondary)
                                    .child(row.folder.clone()),
                            ),
                    )
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.send(
                            CodeCommand::Resume {
                                session_id: id.clone(),
                            },
                            cx,
                        );
                    })),
            )
            .into_any_element()
    }

    fn project(
        &mut self,
        snapshot: &Snapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let mut body = v_flex()
            .w_full()
            .max_w(t.layout.reading_width)
            .min_w_0()
            .gap(t.space.large)
            .p(t.space.large);
        if let Some(session) = &snapshot.active {
            let id = session.id.clone();
            let path = session.folder.clone();
            body = body
                .child(
                    h_flex()
                        .min_w_0()
                        .flex_wrap()
                        .items_start()
                        .gap(t.space.small)
                        .child(
                            div()
                                .id("code-session-title")
                                .test_support()
                                // A zero basis lets the buttons squeeze a long title to a
                                // sliver; a real basis wraps them onto their own line instead.
                                .flex_1()
                                .flex_basis(t.layout.card_min_width)
                                .min_w_0()
                                .whitespace_normal()
                                .sovra_text(TextRole::PageTitle, cx)
                                .child(session.title.clone()),
                        )
                        .child(
                            design::button("code-rename", "Rename", cx)
                                .ghost()
                                .disabled(self.pending.is_some())
                                .on_click(cx.listener(|view, _, window, cx| {
                                    if let Some(session) = view.active(cx) {
                                        view.title.update(cx, |input, cx| {
                                            input.set_value(session.title, window, cx);
                                        });
                                        view.panels.rename = true;
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(
                            design::button("code-archive", "Archive", cx)
                                .ghost()
                                .disabled(self.pending.is_some())
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.send(
                                        CodeCommand::Archive {
                                            session_id: id.clone(),
                                        },
                                        cx,
                                    );
                                })),
                        ),
                )
                .child(
                    design::button("code-project-path", "", cx)
                        .ghost()
                        .w_full()
                        .accessibility_label("Copy project folder path")
                        .tooltip(path.clone())
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .truncate()
                                .sovra_text(TextRole::Caption, cx)
                                .child(path.clone()),
                        )
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(path.clone()));
                        }),
                );
            if self.panels.rename {
                body = body.child(
                    v_flex()
                        .min_w_0()
                        .gap(t.space.small)
                        .child(
                            Input::new(&self.title)
                                .id("code-session-name")
                                .aria_label("Session name")
                                .w_full(),
                        )
                        .child(
                            h_flex()
                                .flex_wrap()
                                .gap(t.space.small)
                                .child(
                                    design::primary_button("code-save-name", "Save name", cx)
                                        .disabled(self.pending.is_some())
                                        .on_click(cx.listener(|view, _, _, cx| view.rename(cx))),
                                )
                                .child(
                                    design::button("code-cancel-name", "Cancel", cx)
                                        .ghost()
                                        .on_click(cx.listener(|view, _, _, cx| {
                                            view.panels.rename = false;
                                            cx.notify();
                                        })),
                                ),
                        ),
                );
            }
            body = body.child(
                v_flex()
                    .min_w_0()
                    .gap(t.space.small)
                    .child(
                        div()
                            .sovra_text(TextRole::SectionTitle, cx)
                            .child("Permissions"),
                    )
                    .child(
                        div().w_full().h(t.layout.control_height).child(
                            Select::new(&self.mode)
                                .cursor_pointer()
                                .id("code-mode")
                                .accessibility_label("Code permission mode")
                                .disabled(self.pending.is_some())
                                .size_full(),
                        ),
                    )
                    .child(
                        div()
                            .whitespace_normal()
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(t.text_secondary)
                            .child(mode_description(session.mode)),
                    ),
            );
            body = body.child(v_flex().min_w_0().gap(t.space.small)
                .child(h_flex().min_w_0().flex_wrap().gap(t.space.small)
                    .child(div().flex_1().sovra_text(TextRole::SectionTitle, cx).child("Model"))
                    .child(design::button("code-manage-models", "Manage models", cx).ghost().on_click(cx.listener(|view, _, _, cx| {
                        let _ = view.shell.update(cx, |shell, cx| shell.select_tab(NavTab::Models, cx));
                    }))))
                .child(div().w_full().h(t.layout.control_height).child(Select::new(&self.model).cursor_pointer().id("code-model").accessibility_label("Code session model").disabled(self.pending.is_some()).size_full()))
                .child(div().whitespace_normal().sovra_text(TextRole::Caption, cx).text_color(t.text_secondary).child("Models with confirmed tool support appear first. Your choice applies to this session.")));
            let draft = self.draft(session, window, cx);
            let saved = draft.read(cx).value().as_ref() == session.draft;
            let copy = draft.clone();
            body = body.child(
                v_flex()
                    .min_w_0()
                    .gap(t.space.small)
                    .child(
                        h_flex()
                            .min_w_0()
                            .flex_wrap()
                            .gap(t.space.small)
                            .child(
                                div()
                                    .flex_1()
                                    .sovra_text(TextRole::SectionTitle, cx)
                                    .child("Your next change"),
                            )
                            .child(
                                design::button("code-copy-draft", "Copy draft", cx)
                                    .ghost()
                                    .on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            copy.read(cx).value().to_string(),
                                        ));
                                    }),
                            ),
                    )
                    .child(
                        div().id("code-draft").test_support().w_full().child(
                            Textarea::new(&draft)
                                .aria_label("Describe your next code change")
                                .w_full(),
                        ),
                    )
                    .child(
                        div()
                            .id("code-draft-status")
                            .test_support()
                            .role(Role::Status)
                            .aria_label(if snapshot.draft_error.is_some() {
                                "Draft could not be saved"
                            } else if saved {
                                "Draft saved"
                            } else {
                                "Saving draft"
                            })
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(t.text_secondary)
                            .child(snapshot.draft_error.clone().unwrap_or_else(|| {
                                if saved {
                                    "Draft saved on this computer.".into()
                                } else {
                                    "Saving draft…".into()
                                }
                            })),
                    ),
            );
            body = body.child(
                design::button(
                    "code-instructions",
                    format!("Project instructions · {} files", snapshot.files.len()),
                    cx,
                )
                .ghost()
                .selected(self.panels.instructions)
                .on_click(cx.listener(|view, _, _, cx| {
                    view.panels.instructions = !view.panels.instructions;
                    cx.notify();
                })),
            );
            if self.panels.instructions {
                body = body.child(div().whitespace_normal().sovra_text(TextRole::Caption, cx).child("Instructions apply from the project root to this folder. Permission controls still apply."));
                for file in &snapshot.files {
                    body = body.child(
                        div()
                            .min_w_0()
                            .whitespace_normal()
                            .font_family(cx.theme().mono_font_family.clone())
                            .child(file.clone()),
                    );
                }
                if snapshot.files.is_empty() {
                    body = body.child(
                        div()
                            .whitespace_normal()
                            .sovra_text(TextRole::Caption, cx)
                            .child("No AGENTS.md or CLAUDE.md files were found for this folder."),
                    );
                }
            }
        } else {
            body = body.items_center().py(t.space.section)
                .child(Icon::new(IconName::FolderOpen).size(t.layout.logo_medium))
                .child(div().sovra_text(TextRole::Display, cx).child("Start with a project"))
                .child(div().whitespace_normal().text_center().sovra_text(TextRole::Body, cx).text_color(t.text_secondary).child("Choose a folder on this computer. Keep separate sessions for each task, with your own model and permission settings."))
                .child(design::primary_button("code-start-project", "Open project", cx).icon(IconName::FolderOpen).disabled(self.pending.is_some() || self.picking).on_click(cx.listener(Self::open_clicked)));
        }
        div()
            .id("code-workspace-scroll")
            .test_support()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .overflow_y_scroll()
            .child(h_flex().w_full().min_w_0().justify_center().child(body))
            .into_any_element()
    }

    fn open_clicked(
        &mut self,
        _: &gpui_kit::ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.choose_folder(window, cx);
    }
}

impl Render for CodeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = design::tokens(cx);
        let snapshot = self.snapshot(cx);
        self.sync_controls(&snapshot, window, cx);
        let docked = self.width_class.fits_detail_pane();
        let mut root = v_flex()
            .id("code-workspace")
            .test_support()
            .key_context("CodeWorkspace")
            .relative()
            .size_full()
            .min_w_0()
            .min_h_0()
            .sovra_surface(Surface::Canvas, cx)
            .on_action(
                cx.listener(|view, _: &OpenProject, window, cx| view.choose_folder(window, cx)),
            )
            .on_action(cx.listener(|view, _: &ToggleSessions, _, cx| {
                view.panels.sessions = !view.panels.sessions;
                cx.notify();
            }))
            .on_action(cx.listener(|view, _: &ClosePanel, _, cx| {
                view.panels.sessions = false;
                view.panels.rename = false;
                cx.notify();
            }))
            .child(design::width_probe(cx, |view: &mut Self| {
                &mut view.width_class
            }))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .flex_shrink_0()
                    .gap(t.space.small)
                    .p(t.space.small)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        design::button("code-toggle-sessions", "Sessions", cx)
                            .ghost()
                            .icon(IconName::PanelLeftOpen)
                            .selected(self.panels.sessions)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.panels.sessions = !view.panels.sessions;
                                cx.notify();
                            })),
                    )
                    .child(div().flex_1().min_w_0())
                    .child(
                        design::button("code-open-project", "Open project", cx)
                            .icon(IconName::FolderOpen)
                            .disabled(self.pending.is_some() || self.picking)
                            .on_click(cx.listener(Self::open_clicked)),
                    ),
            );
        if self.pending.is_some() || self.picking {
            root = root.child(
                div()
                    .id("code-operation-status")
                    .test_support()
                    .role(Role::Status)
                    .aria_label("Working on your session")
                    .px(t.space.medium)
                    .sovra_text(TextRole::Caption, cx)
                    .child(if self.picking {
                        "Choose a project folder…"
                    } else if !snapshot.loaded {
                        "Opening your sessions…"
                    } else {
                        "Saving your session…"
                    }),
            );
        } else if let Some(error) = self.notice.as_ref().or(snapshot.error.as_ref()) {
            root = root.child(
                h_flex()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.small)
                    .p(t.space.small)
                    .child(
                        div()
                            .id("code-error")
                            .test_support()
                            .role(Role::Alert)
                            .aria_label(error.clone())
                            .min_w_0()
                            .flex_1()
                            .whitespace_normal()
                            .sovra_text(TextRole::Caption, cx)
                            .child(error.clone()),
                    )
                    .child(
                        design::button("code-retry", "Retry", cx).on_click(cx.listener(
                            |view, _, _, cx| {
                                if let Some(command) = view.retry.clone() {
                                    view.send(command, cx);
                                } else {
                                    view.load(cx);
                                }
                            },
                        )),
                    ),
            );
        }
        let mut panes = h_flex().flex_1().min_w_0().min_h_0();
        if self.panels.sessions && docked {
            panes = panes
                .child(
                    div()
                        .w(t.layout.sidebar_width)
                        .h_full()
                        .min_h_0()
                        .flex_shrink_0()
                        .border_r_1()
                        .border_color(cx.theme().border)
                        .child(self.sessions(&snapshot, cx)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .h_full()
                        .child(self.project(&snapshot, window, cx)),
                );
        } else {
            let main = if self.panels.sessions {
                self.sessions(&snapshot, cx)
            } else {
                self.project(&snapshot, window, cx)
            };
            panes = panes.child(div().flex_1().min_w_0().min_h_0().h_full().child(main));
        }
        root.child(panes)
    }
}

fn model_value(key: &ModelKey) -> String {
    format!(
        "{}:{}{}",
        key.connection_id.len(),
        key.connection_id,
        key.model_id
    )
}

fn mode_description(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::Manual => "Review edits and changing commands before they run.",
        PermissionMode::AcceptEdits => {
            "Allow project edits. Changing commands still ask for approval."
        }
        PermissionMode::Plan => "Explore the project and prepare a plan before editing files.",
        PermissionMode::Auto => {
            "Allow project edits; commands need approval unless safely sandboxed."
        }
        PermissionMode::Bypass => {
            "Use the active sandbox without routine approval prompts. Explicit ask and deny rules still apply."
        }
    }
}

fn acknowledges(command: &CodeCommand, event: &CodeEvent) -> bool {
    if matches!(event, CodeEvent::Error(_)) {
        return true;
    }
    match (command, event) {
        (CodeCommand::Load, CodeEvent::Loaded { .. })
        | (CodeCommand::Open { .. }, CodeEvent::Opened(_)) => true,
        (CodeCommand::Resume { session_id }, CodeEvent::Opened(session)) => {
            *session_id == session.id
        }
        (CodeCommand::Rename { session_id: a, .. }, CodeEvent::Renamed { session_id: b, .. })
        | (CodeCommand::Archive { session_id: a }, CodeEvent::Archived { session_id: b })
        | (
            CodeCommand::SetMode { session_id: a, .. },
            CodeEvent::ModeChanged { session_id: b, .. },
        )
        | (
            CodeCommand::SetModel { session_id: a, .. },
            CodeEvent::ModelChanged { session_id: b, .. },
        ) => a == b,
        _ => false,
    }
}
