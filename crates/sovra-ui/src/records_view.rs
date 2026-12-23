//! Outside parties, pieces of work, packs, plans and the record settings: one page
//! whose forms are drawn from `sovra_core::records::KINDS`. Saved state is folded by
//! the shell; inputs stay here until the runtime confirms a save, including a failed one.

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _,
    button::ButtonVariants as _,
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputState, Textarea, TextareaState},
    v_flex,
};
use gpui_kit::{
    App, ClipboardItem, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Task,
    TestSupportExt as _, WeakEntity, Window, div,
};
use sovra_core::Command;
use sovra_core::decisions::{DecisionEvidence, DecisionPerson, decision_time};
use sovra_core::records::{
    CompanyRecord, Finding, KindSpec, LinkChoice, LinkLive, Prepared, RECORD_PAGE_SIZE, RecordBook,
    RecordCommand, RecordDraft, RecordEvent, RecordKind, RecordLink, RecordPage, RecordSettings,
    RecordVersion, Section, links,
};

use crate::{
    RuntimeClient,
    design::{self, SovraStyled as _, Surface, TextRole},
    shell::Shell,
    widgets::record_fields::{input, now, reading, record_pages, textarea},
};

struct SectionInput {
    heading: String,
    text: Entity<TextareaState>,
    /// The same wording in the second language. It is never the record.
    beside: Entity<TextareaState>,
}

struct Editor {
    id: Option<String>,
    revision: u64,
    title: Entity<InputState>,
    type_label: String,
    sections: Vec<SectionInput>,
    /// One name or sentence on each line.
    lists: Vec<Entity<TextareaState>>,
    date: Entity<InputState>,
    links: Vec<(LinkChoice, bool)>,
    passages: Vec<(DecisionEvidence, bool)>,
    people: Vec<(DecisionPerson, bool)>,
    second_language: String,
}

struct SettingsForm {
    revision: u64,
    language: Entity<InputState>,
    second_language: Entity<InputState>,
    computer: Entity<InputState>,
    /// One heading on each line.
    headings: Entity<TextareaState>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    List,
    Detail,
    Edit,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Confirmation {
    Discard,
    Accept,
    Close,
}

/// What the check for a clash last said about the form on screen.
struct Checked {
    findings: Vec<Finding>,
    works: usize,
    /// A save is waiting for the person to read these.
    held: bool,
}

pub(crate) struct RecordsView {
    shell: WeakEntity<Shell>,
    /// The person's zone, from the runtime via the shell. UTC until reported.
    zone: sovra_core::LocalZone,
    kind: RecordKind,
    page: Page,
    editor: Option<Editor>,
    /// A form was asked for and waits for what it needs; `true` edits the open record.
    preparing: Option<bool>,
    prepared: Option<Box<Prepared>>,
    settings: SettingsForm,
    /// Saved settings arrived and the form has not shown them yet.
    fill_settings: Option<Box<RecordSettings>>,
    close_reason: Entity<TextareaState>,
    reset_reason: bool,
    confirmation: Option<Confirmation>,
    checked: Option<Checked>,
    pending: bool,
    error: Option<String>,
    history: bool,
    scroll: gpui_kit::ScrollHandle,
    _tick: Task<()>,
}

fn lines(state: &Entity<TextareaState>, cx: &App) -> Vec<String> {
    state
        .read(cx)
        .value()
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

/// A saved answer as a pack quotes it: the file, the lines and the day it was read.
fn passage(
    answer: &sovra_core::file_index::DatedAnswer,
    zone: &sovra_core::LocalZone,
) -> DecisionEvidence {
    DecisionEvidence {
        reference: format!(
            "File: {}, lines {}–{}. {}",
            answer.file(),
            answer.start_line(),
            answer.end_line(),
            answer.read_date_sentence(zone)
        ),
        passage: answer.wording().to_owned(),
    }
}

impl Editor {
    fn new(
        prepared: &Prepared,
        record: Option<&CompanyRecord>,
        answers: Vec<DecisionEvidence>,
        by: Option<&DecisionPerson>,
        window: &mut Window,
        cx: &mut Context<RecordsView>,
    ) -> Self {
        let spec = prepared.kind.spec();
        let draft = record
            .and_then(|record| record.current().ok())
            .map(|version| version.draft.clone())
            .unwrap_or_default();
        let headings = if spec.headings.is_empty() {
            prepared.settings.headings()
        } else {
            spec.headings
                .iter()
                .map(|heading| (*heading).to_owned())
                .collect()
        };
        let sections = headings
            .into_iter()
            .map(|heading| {
                let saved = draft
                    .sections
                    .iter()
                    .find(|section| section.heading == heading);
                SectionInput {
                    text: textarea(
                        saved.map_or("", |section| section.text.as_str()),
                        window,
                        cx,
                    ),
                    beside: textarea(
                        saved.map_or("", |section| section.beside.as_str()),
                        window,
                        cx,
                    ),
                    heading,
                }
            })
            .collect();
        // Records ticked earlier stay on the form even when they are past the first page of choices.
        let mut links: Vec<(LinkChoice, bool)> = prepared
            .choices
            .iter()
            .map(|choice| {
                let ticked = draft
                    .links
                    .iter()
                    .any(|link| link.to == choice.to && link.id == choice.id);
                (choice.clone(), ticked)
            })
            .collect();
        for link in &draft.links {
            if let Some(seen) = &link.seen
                && !links
                    .iter()
                    .any(|(choice, _)| choice.to == link.to && choice.id == link.id)
            {
                links.push((
                    LinkChoice {
                        to: link.to,
                        id: link.id.clone(),
                        title: seen.title.clone(),
                        status: seen.status.clone(),
                    },
                    true,
                ));
            }
        }
        let mut passages: Vec<(DecisionEvidence, bool)> = draft
            .passages
            .iter()
            .map(|passage| (passage.clone(), true))
            .collect();
        for answer in answers {
            if !passages.iter().any(|(passage, _)| *passage == answer) {
                passages.push((answer, false));
            }
        }
        let people = prepared
            .people
            .iter()
            .map(|person| {
                let on_it = draft
                    .members
                    .iter()
                    .any(|member| member.account_id == person.account_id)
                    || by.is_some_and(|by| by.account_id == person.account_id);
                (person.clone(), on_it)
            })
            .collect();
        Self {
            id: record.map(|record| record.id.clone()),
            revision: record.map_or(0, |record| record.revision),
            title: input(&draft.title, window, cx),
            type_label: if draft.type_label.is_empty() {
                spec.types.first().copied().unwrap_or_default().to_owned()
            } else {
                draft.type_label.clone()
            },
            sections,
            lists: spec
                .lists
                .iter()
                .enumerate()
                .map(|(index, _)| textarea(&draft.list(index).join("\n"), window, cx))
                .collect(),
            date: input(&draft.date, window, cx),
            links,
            passages,
            people,
            second_language: prepared.settings.languages().second,
        }
    }

    fn draft(&self, cx: &App) -> RecordDraft {
        RecordDraft {
            title: self.title.read(cx).value().trim().into(),
            type_label: self.type_label.clone(),
            sections: self
                .sections
                .iter()
                .map(|section| Section {
                    heading: section.heading.clone(),
                    text: section.text.read(cx).value().to_string(),
                    beside: section.beside.read(cx).value().to_string(),
                })
                .collect(),
            lists: self.lists.iter().map(|list| lines(list, cx)).collect(),
            date: self.date.read(cx).value().trim().into(),
            links: self
                .links
                .iter()
                .filter(|(_, ticked)| *ticked)
                .map(|(choice, _)| RecordLink {
                    to: choice.to,
                    id: choice.id.clone(),
                    seen: None,
                })
                .collect(),
            passages: self
                .passages
                .iter()
                .filter(|(_, ticked)| *ticked)
                .map(|(passage, _)| passage.clone())
                .collect(),
            members: self
                .people
                .iter()
                .filter(|(_, ticked)| *ticked)
                .map(|(person, _)| person.clone())
                .collect(),
        }
    }
}

impl RecordsView {
    pub(crate) fn new(
        shell: WeakEntity<Shell>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            shell,
            zone: sovra_core::LocalZone::utc(),
            kind: RecordKind::Party,
            page: Page::List,
            editor: None,
            preparing: None,
            prepared: None,
            settings: SettingsForm {
                revision: 0,
                language: input("", window, cx),
                second_language: input("", window, cx),
                computer: input("", window, cx),
                headings: textarea("", window, cx),
            },
            fill_settings: None,
            close_reason: textarea("", window, cx),
            reset_reason: false,
            confirmation: None,
            checked: None,
            pending: false,
            error: None,
            history: false,
            scroll: gpui_kit::ScrollHandle::new(),
            // Dates fall due while the page is open.
            _tick: cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(60))
                        .await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            }),
        }
    }

    fn spec(&self) -> &'static KindSpec {
        self.kind.spec()
    }

    /// The shared record book: a handle to it, not a copy of every record.
    fn book(&self, cx: &App) -> std::sync::Arc<RecordBook> {
        self.shell
            .upgrade()
            .map(|shell| shell.read(cx).state.records.clone())
            .unwrap_or_default()
    }

    fn person(&self, cx: &App) -> Option<DecisionPerson> {
        self.shell.upgrade().and_then(|shell| {
            shell
                .read(cx)
                .state
                .auth
                .session()
                .map(DecisionPerson::from)
        })
    }

    /// The open record, when it is one of the kind on screen.
    fn open<'a>(&self, book: &'a RecordBook) -> Option<&'a CompanyRecord> {
        book.open
            .as_deref()
            .filter(|record| record.kind == self.kind)
    }

    fn send(&mut self, command: RecordCommand, cx: &mut Context<Self>) {
        self.error = None;
        match cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Records(command))
        {
            Ok(()) => self.pending = true,
            Err(error) => self.error = Some(format!("Your changes are still here. {error}")),
        }
        cx.notify();
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.scroll.set_offset(gpui_kit::Point::default());
        if self.page == Page::Settings {
            self.send(RecordCommand::LoadSettings, cx);
        } else {
            self.page = Page::List;
            self.send(
                RecordCommand::Load {
                    kind: self.kind,
                    offset: 0,
                },
                cx,
            );
        }
    }

    pub(crate) fn show(&mut self, page: RecordPage, cx: &mut Context<Self>) {
        if self.editor.is_some() || self.pending {
            // Leaving would lose the form: say so and stay.
            if self.editor.is_some() && page != RecordPage::Kind(self.kind) {
                self.error = Some(format!(
                    "Finish or discard the {} already open first. Your draft is still here.",
                    self.spec().one
                ));
            }
            cx.notify();
            return;
        }
        self.confirmation = None;
        self.checked = None;
        match page {
            RecordPage::Kind(kind) => {
                self.kind = kind;
                self.page = Page::List;
            }
            RecordPage::Settings => self.page = Page::Settings,
        }
        self.load(cx);
    }

    /// Dates fall due at the person's own midnight.
    pub(crate) fn set_zone(&mut self, zone: sovra_core::LocalZone, cx: &mut Context<Self>) {
        if self.zone != zone {
            self.zone = zone;
            cx.notify();
        }
    }

    pub(crate) fn apply(&mut self, event: &RecordEvent, cx: &mut Context<Self>) {
        self.pending = false;
        self.confirmation = None;
        self.error = None;
        match event {
            RecordEvent::Saved { .. } | RecordEvent::Opened { .. } => {
                if matches!(event, RecordEvent::Saved { .. }) {
                    self.editor = None;
                    self.checked = None;
                }
                self.reset_reason = true;
                self.page = Page::Detail;
                self.history = false;
                self.scroll.set_offset(gpui_kit::Point::default());
            }
            RecordEvent::Listed { .. } => {}
            RecordEvent::Prepared(prepared) => {
                if self.preparing.is_some() {
                    self.prepared = Some(prepared.clone());
                }
            }
            RecordEvent::Checked {
                findings,
                works,
                held,
            } => {
                self.checked = Some(Checked {
                    findings: findings.clone(),
                    works: *works,
                    held: *held,
                });
                self.scroll.set_offset(gpui_kit::Point::default());
            }
            RecordEvent::Settings(settings) => self.fill_settings = Some(settings.clone()),
            RecordEvent::Error(message) => {
                self.preparing = None;
                self.error = Some(message.clone());
                self.scroll.set_offset(gpui_kit::Point::default());
            }
        }
        cx.notify();
    }

    /// Asks the runtime for what a form needs; the form opens when it answers.
    fn prepare(&mut self, edit: bool, cx: &mut Context<Self>) {
        if self.editor.is_some() || self.pending {
            return;
        }
        self.preparing = Some(edit);
        self.prepared = None;
        self.checked = None;
        if self.spec().working {
            // A pack may quote saved answers; make sure the newest are on hand.
            let _ = cx.global::<RuntimeClient>().0.send(Command::FileIndex(
                sovra_core::file_index::IndexCommand::ListAnswers { before: None },
            ));
        }
        self.send(RecordCommand::Prepare { kind: self.kind }, cx);
    }

    /// Builds the form once what it needs has arrived. Inputs need the window.
    fn open_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prepared) = self.prepared.take() else {
            return;
        };
        let Some(edit) = self.preparing.take() else {
            return;
        };
        if prepared.kind != self.kind {
            return;
        }
        let book = self.book(cx);
        let record = if edit {
            let Some(record) = self.open(&book) else {
                return;
            };
            Some(record)
        } else {
            None
        };
        let answers: Vec<DecisionEvidence> = self
            .shell
            .upgrade()
            .map(|shell| {
                shell
                    .read(cx)
                    .file_index
                    .state
                    .saved_answers
                    .iter()
                    .map(|answer| passage(answer, &self.zone))
                    .collect()
            })
            .unwrap_or_default();
        let by = self.person(cx);
        self.editor = Some(Editor::new(
            &prepared,
            record,
            if prepared.kind.spec().working {
                answers
            } else {
                Vec::new()
            },
            by.as_ref(),
            window,
            cx,
        ));
        self.page = Page::Edit;
        self.confirmation = None;
        self.error = None;
        self.scroll.set_offset(gpui_kit::Point::default());
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        if self.editor.is_some() {
            self.confirmation = Some(Confirmation::Discard);
            self.scroll.set_offset(gpui_kit::Point::default());
            cx.notify();
        } else {
            self.page = Page::List;
            self.load(cx);
        }
    }

    fn save(&mut self, acknowledged: bool, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else { return };
        let draft = editor.draft(cx);
        if let Err(error) = draft.validate(self.kind) {
            self.error = Some(error.to_string());
            self.scroll.set_offset(gpui_kit::Point::default());
            cx.notify();
            return;
        }
        self.checked = None;
        self.send(
            RecordCommand::Save {
                kind: self.kind,
                id: editor.id.clone(),
                expected_revision: editor.revision,
                draft: Box::new(draft),
                acknowledged,
            },
            cx,
        );
    }

    fn check(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else { return };
        let draft = editor.draft(cx);
        if let Err(error) = draft.validate(self.kind) {
            self.error = Some(error.to_string());
            self.scroll.set_offset(gpui_kit::Point::default());
            cx.notify();
            return;
        }
        self.checked = None;
        self.send(
            RecordCommand::Check {
                id: editor.id.clone(),
                draft: Box::new(draft),
            },
            cx,
        );
    }

    fn save_settings(&mut self, cx: &mut Context<Self>) {
        let form = &self.settings;
        let settings = RecordSettings {
            language: form.language.read(cx).value().trim().into(),
            second_language: form.second_language.read(cx).value().trim().into(),
            computer: form.computer.read(cx).value().trim().into(),
            pack_headings: lines(&form.headings, cx),
            ..RecordSettings::default()
        };
        if let Err(error) = settings.validate() {
            self.error = Some(error.to_string());
            self.scroll.set_offset(gpui_kit::Point::default());
            cx.notify();
            return;
        }
        self.send(
            RecordCommand::SaveSettings {
                expected_revision: form.revision,
                settings: Box::new(settings),
            },
            cx,
        );
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        let book = self.book(cx);
        match (self.confirmation.take(), self.open(&book)) {
            (Some(Confirmation::Discard), _) => {
                self.editor = None;
                self.checked = None;
                self.page = Page::List;
                self.load(cx);
            }
            (Some(Confirmation::Accept), Some(record)) => self.send(
                RecordCommand::Accept {
                    kind: record.kind,
                    id: record.id.clone(),
                    expected_revision: record.revision,
                },
                cx,
            ),
            (Some(Confirmation::Close), Some(record)) => self.send(
                RecordCommand::Close {
                    kind: record.kind,
                    id: record.id.clone(),
                    expected_revision: record.revision,
                    reason: self.close_reason.read(cx).value().to_string(),
                },
                cx,
            ),
            (Some(Confirmation::Accept | Confirmation::Close), None) | (None, _) => {}
        }
        cx.notify();
    }

    fn list(&self, book: &RecordBook, cx: &mut Context<Self>) -> gpui_kit::Div {
        let t = design::tokens(cx);
        let spec = self.spec();
        let mut list = v_flex().w_full().min_w_0().gap(t.space.medium).child(
            design::button("record-new", format!("New {}", spec.one), cx)
                .disabled(self.pending)
                .on_click(cx.listener(|view, _, _, cx| view.prepare(false, cx))),
        );
        let listed = book.kind == Some(self.kind);
        if !listed || book.records.is_empty() {
            list = list.child(format!("No {} on this page yet.", spec.one));
        }
        for (index, record) in book.records.iter().enumerate().filter(|_| listed) {
            let id = record.id.clone();
            let kind = record.kind;
            let mut words = format!(
                "{} · {}",
                record.type_label,
                record.status(now(), &self.zone).label(kind)
            );
            if !record.date.is_empty()
                && let Some(date) = spec.date
            {
                words = format!("{words} · {}: {}", date.label, record.date);
            }
            let mut card = v_flex()
                .id(("record-card", index))
                .test_support()
                .w_full()
                .min_w_0()
                .gap(t.space.small)
                .p(t.space.medium)
                .sovra_surface(Surface::Matte, cx)
                .child(
                    div()
                        .id(("record-card-title", index))
                        .test_support()
                        .role(Role::Note)
                        .aria_label(record.title.clone())
                        .min_w_0()
                        .sovra_text(TextRole::SectionTitle, cx)
                        .child(record.title.clone()),
                )
                .child(
                    div()
                        .id(("record-card-status", index))
                        .test_support()
                        .role(Role::Note)
                        .aria_label(words.clone())
                        .child(words),
                );
            card = if record.hidden {
                let hidden_text = if record.owner.is_empty() {
                    "It is kept apart. Only the people on it can open it.".to_owned()
                } else {
                    format!(
                        "It is kept apart. Only the people on it can open it. Ask {}.",
                        record.owner
                    )
                };
                card.child(
                    div()
                        .id(("record-card-hidden", index))
                        .test_support()
                        .role(Role::Note)
                        .aria_label(hidden_text.clone())
                        .child(hidden_text),
                )
            } else {
                card.child(
                    design::button(("record-open", index), format!("Open {}", spec.one), cx)
                        .disabled(self.pending)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.send(
                                RecordCommand::Open {
                                    kind,
                                    id: id.clone(),
                                },
                                cx,
                            );
                        })),
                )
            };
            list = list.child(card);
        }
        let kind = self.kind;
        let previous = book.offset.saturating_sub(RECORD_PAGE_SIZE);
        let next = book.offset.saturating_add(RECORD_PAGE_SIZE);
        list.child(
            h_flex()
                .flex_wrap()
                .gap(t.space.small)
                .child(
                    design::button("record-previous", "Previous page", cx)
                        .disabled(self.pending || !listed || book.offset == 0)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.send(
                                RecordCommand::Load {
                                    kind,
                                    offset: previous,
                                },
                                cx,
                            );
                        })),
                )
                .child(
                    design::button("record-next", "Next page", cx)
                        .disabled(self.pending || !listed || !book.more)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.send(RecordCommand::Load { kind, offset: next }, cx);
                        })),
                ),
        )
    }

    fn form(&self, cx: &mut Context<Self>) -> gpui_kit::Div {
        let t = design::tokens(cx);
        let spec = self.spec();
        let Some(editor) = &self.editor else {
            return div();
        };
        let mut form = v_flex().w_full().min_w_0().gap(t.space.medium);
        form = form.child(if spec.second_person {
            "Saving keeps a draft. A second person must sign in with their own account and accept it before it counts as the company's plan."
        } else if spec.walled {
            "Saving keeps this work apart: only the people ticked below can open it. Before it is saved, Sovra checks the names against every open piece of work."
        } else if spec.working {
            "Saving keeps this pack as it is now, with what each decision and document said on this day. Nothing is sent to anyone."
        } else {
            "Saving keeps this page and every earlier version of it. Nothing is sent to anyone."
        });
        form = form.child(field(
            spec.name_label.to_owned(),
            Input::new(&editor.title)
                .id("record-title")
                .aria_label(spec.name_label)
                .disabled(self.pending),
            cx,
        ));
        let mut types = h_flex().w_full().min_w_0().flex_wrap().gap(t.space.small);
        for (index, label) in spec.types.iter().enumerate() {
            let picked = editor.type_label == *label;
            types = types.child(
                design::button(("record-type", index), *label, cx)
                    .selected(picked)
                    .toggled(picked)
                    .disabled(self.pending)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if let Some(editor) = &mut view.editor {
                            (*label).clone_into(&mut editor.type_label);
                        }
                        cx.notify();
                    })),
            );
        }
        form = form.child(field("What kind is it?".to_owned(), types, cx));
        for (index, section) in editor.sections.iter().enumerate() {
            form = form.child(field(
                section.heading.clone(),
                Textarea::new(&section.text)
                    .accessibility_id(format!("record-section-{index}"))
                    .aria_label(section.heading.clone())
                    .disabled(self.pending),
                cx,
            ));
            if !editor.second_language.is_empty() {
                let label = format!(
                    "{} — in {} (beside the record, not the record)",
                    section.heading, editor.second_language
                );
                form = form.child(field(
                    label.clone(),
                    Textarea::new(&section.beside)
                        .accessibility_id(format!("record-beside-{index}"))
                        .aria_label(label)
                        .disabled(self.pending),
                    cx,
                ));
            }
        }
        for (index, (label, list)) in spec.lists.iter().zip(&editor.lists).enumerate() {
            let label = format!("{label} — one on each line");
            form = form.child(field(
                label.clone(),
                Textarea::new(list)
                    .accessibility_id(format!("record-list-{index}"))
                    .aria_label(label)
                    .disabled(self.pending),
                cx,
            ));
        }
        if let Some(date) = spec.date {
            form = form.child(field(
                date.label.to_owned(),
                Input::new(&editor.date)
                    .id("record-date")
                    .aria_label(date.label)
                    .disabled(self.pending),
                cx,
            ));
        }
        if !spec.links.is_empty() {
            form = form.child(if editor.links.is_empty() {
                "There is no decision or outside party to tie this to yet. Save one first, then come back."
            } else {
                "Tie this to the decisions and outside parties it depends on. Sovra reads each one again whenever this is opened and says if it has changed."
            });
            for (index, (choice, ticked)) in editor.links.iter().enumerate() {
                form = form.child(
                    Checkbox::new(("record-link", index))
                        .cursor_pointer()
                        .label(format!(
                            "{}: {} — {}",
                            choice.to.label(),
                            choice.title,
                            choice.status
                        ))
                        .checked(*ticked)
                        .disabled(self.pending)
                        .on_click(cx.listener(move |view, checked: &bool, _, cx| {
                            if let Some(editor) = &mut view.editor
                                && let Some(link) = editor.links.get_mut(index)
                            {
                                link.1 = *checked;
                            }
                            cx.notify();
                        })),
                );
            }
        }
        if spec.working {
            form = form.child(if editor.passages.is_empty() {
                "No saved answers yet. On Your folders, choose Save this answer under a passage to quote it in a pack."
            } else {
                "Saved answers to quote. Each keeps the file, the lines and the wording as it was read that day."
            });
            for (index, (passage, ticked)) in editor.passages.iter().enumerate() {
                form = form.child(
                    Checkbox::new(("record-passage", index))
                        .cursor_pointer()
                        .label(format!("{} “{}”", passage.reference, passage.passage))
                        .checked(*ticked)
                        .disabled(self.pending)
                        .on_click(cx.listener(move |view, checked: &bool, _, cx| {
                            if let Some(editor) = &mut view.editor
                                && let Some(passage) = editor.passages.get_mut(index)
                            {
                                passage.1 = *checked;
                            }
                            cx.notify();
                        })),
                );
            }
        }
        if spec.walled {
            form = form.child(
                "Who can open this work? You stay on it. People are the accounts on this computer.",
            );
            let me = self.person(cx);
            for (index, (person, ticked)) in editor.people.iter().enumerate() {
                let mine = me
                    .as_ref()
                    .is_some_and(|me| me.account_id == person.account_id);
                form = form.child(
                    Checkbox::new(("record-member", index))
                        .cursor_pointer()
                        .label(person.name.clone())
                        .checked(*ticked || mine)
                        .disabled(self.pending || mine)
                        .on_click(cx.listener(move |view, checked: &bool, _, cx| {
                            if let Some(editor) = &mut view.editor
                                && let Some(person) = editor.people.get_mut(index)
                            {
                                person.1 = *checked;
                            }
                            cx.notify();
                        })),
                );
            }
            form = form.child(
                design::button("record-check", "Check for a clash", cx)
                    .disabled(self.pending)
                    .on_click(cx.listener(|view, _, _, cx| view.check(cx))),
            );
        }
        form.child(
            design::button(
                "record-save",
                if self.pending {
                    "Saving…".to_owned()
                } else if editor.id.is_some() {
                    "Save a new version".to_owned()
                } else {
                    format!("Save {}", spec.one)
                },
                cx,
            )
            .primary()
            .disabled(self.pending)
            .on_click(cx.listener(|view, _, _, cx| view.save(false, cx))),
        )
    }

    /// What the check for a clash said, and the way to go ahead after reading it.
    fn clashes(&self, checked: &Checked, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let t = design::tokens(cx);
        let works = match checked.works {
            1 => "1 other open piece of work".to_owned(),
            count => format!("{count} other open pieces of work"),
        };
        let summary = if checked.findings.is_empty() {
            format!("No clash found. Sovra read {works}.")
        } else {
            format!(
                "Sovra read {works} and found the names below in more than one place. It matches names as you wrote them; whether this is a problem is your call."
            )
        };
        let mut panel = v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .p(t.space.medium)
            .sovra_surface(Surface::Matte, cx)
            .child(summary.clone());
        for (slot, finding) in checked.findings.iter().enumerate() {
            panel = panel.child(reading(
                SharedString::from(format!("record-clash-{slot}")),
                finding.clash.label(),
                &finding.words,
                cx,
            ));
        }
        if checked.held {
            panel = panel.child(
                h_flex()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        design::button("record-go-ahead", "Save this work anyway", cx)
                            .disabled(self.pending)
                            .on_click(cx.listener(|view, _, _, cx| view.save(true, cx))),
                    )
                    .child(
                        design::button("record-hold", "Go back to the form", cx)
                            .disabled(self.pending)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.checked = None;
                                cx.notify();
                            })),
                    ),
            );
        }
        div()
            .id("record-findings")
            .aria_label(summary)
            .test_support()
            .w_full()
            .min_w_0()
            .child(panel)
            .into_any_element()
    }

    fn detail(
        &self,
        record: &CompanyRecord,
        live: &[LinkLive],
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let t = design::tokens(cx);
        let spec = record.kind.spec();
        let Ok(version) = record.current() else {
            return div().child("This record has no saved version.");
        };
        let moved = links::needs_another_look(&version.draft, live);
        let status = record.summary().map_or("Could not read status", |summary| {
            summary.status(now(), &self.zone).label(record.kind)
        });
        let status = if moved && version.closed.is_none() {
            format!("{status} · Needs another look: something it is tied to has changed")
        } else {
            status.to_owned()
        };
        let mut detail = v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .child(
                div()
                    .id("record-status")
                    .aria_label(status.clone())
                    .test_support()
                    .sovra_text(TextRole::SectionTitle, cx)
                    .child(status),
            )
            .child(version_view(spec, version, Some(live), &self.zone, cx))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        design::button("record-edit", "Save a new version", cx)
                            .disabled(self.pending)
                            .on_click(cx.listener(|view, _, _, cx| view.prepare(true, cx))),
                    )
                    .child(
                        design::button(
                            "record-copy",
                            if spec.working {
                                "Copy this pack"
                            } else {
                                "Copy record and history"
                            },
                            cx,
                        )
                        .on_click(cx.listener(|view, _, _, cx| {
                            let book = view.book(cx);
                            if let Some(record) = view.open(&book) {
                                cx.write_to_clipboard(ClipboardItem::new_string(record.text(
                                    now(),
                                    &view.zone,
                                    &book.live,
                                )));
                            }
                        })),
                    )
                    .child(
                        design::button(
                            "record-history",
                            if self.history {
                                "Hide earlier versions"
                            } else {
                                "Earlier versions"
                            },
                            cx,
                        )
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.history = !view.history;
                            cx.notify();
                        })),
                    ),
            );
        if spec.second_person {
            let refusal = self.person(cx).map_or_else(
                || Some("Sign in to accept this.".to_owned()),
                |by| {
                    record
                        .can_accept(&by, now(), &self.zone, live)
                        .err()
                        .map(|error| error.to_string())
                },
            );
            detail = detail.child(
                design::button("record-accept", "Accept as the company's plan", cx)
                    .disabled(self.pending || refusal.is_some())
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.confirmation = Some(Confirmation::Accept);
                        view.scroll.set_offset(gpui_kit::Point::default());
                        cx.notify();
                    })),
            );
            if let Some(refusal) = refusal {
                detail = detail.child(refusal);
            }
        }
        if version.closed.is_none() {
            detail = detail
                .child(field(
                    spec.close_reason.to_owned(),
                    Textarea::new(&self.close_reason)
                        .accessibility_id("record-close-reason")
                        .aria_label(spec.close_reason)
                        .disabled(self.pending),
                    cx,
                ))
                .child(
                    design::button("record-close", spec.close_action, cx)
                        .disabled(self.pending)
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.confirmation = Some(Confirmation::Close);
                            view.scroll.set_offset(gpui_kit::Point::default());
                            cx.notify();
                        })),
                );
        }
        if self.history {
            for (index, earlier) in record.versions.iter().enumerate().rev().skip(1) {
                detail = detail.child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap(t.space.small)
                        .p(t.space.medium)
                        .sovra_surface(Surface::Matte, cx)
                        .child(format!(
                            "Earlier version {} — historical, not the current one",
                            index + 1
                        ))
                        .child(version_view(spec, earlier, None, &self.zone, cx)),
                );
            }
            if record.versions.len() == 1 {
                detail = detail.child("There are no earlier versions.");
            }
        }
        detail
    }

    fn settings(&self, cx: &mut Context<Self>) -> gpui_kit::Div {
        let t = design::tokens(cx);
        let form = &self.settings;
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .child("Your company chooses these once for this computer. Each record keeps the choices that were in force when it was saved.")
            .child(field(
                "Language of record".to_owned(),
                Input::new(&form.language)
                    .id("record-language")
                    .aria_label("Language of record")
                    .disabled(self.pending),
                cx,
            ))
            .child("The wording in this language is the record. Sovra does not translate; a person writes both.")
            .child(field(
                "Second language (optional)".to_owned(),
                Input::new(&form.second_language)
                    .id("record-second-language")
                    .aria_label("Second language (optional)")
                    .disabled(self.pending),
                cx,
            ))
            .child("A second language sits beside the record under each heading and is marked as not the record.")
            .child(field(
                "This computer's name in your records".to_owned(),
                Input::new(&form.computer)
                    .id("record-computer")
                    .aria_label("This computer's name in your records")
                    .disabled(self.pending),
                cx,
            ))
            .child("A pack says which computer it was made on. Use a name your company would recognise, such as Front office laptop.")
            .child(field(
                "Pack headings — one on each line".to_owned(),
                Textarea::new(&form.headings)
                    .accessibility_id("record-pack-headings")
                    .aria_label("Pack headings — one on each line")
                    .disabled(self.pending),
                cx,
            ))
            .child(format!(
                "Every new pack uses these headings. Leave this empty to use: {}.",
                sovra_core::records::DEFAULT_PACK_HEADINGS.join(", ")
            ))
            .child(
                design::button(
                    "record-settings-save",
                    if self.pending {
                        "Saving…"
                    } else {
                        "Save record settings"
                    },
                    cx,
                )
                .primary()
                .disabled(self.pending)
                .on_click(cx.listener(|view, _, _, cx| view.save_settings(cx))),
            )
    }
}

/// A label above one control.
fn field(label: String, control: impl IntoElement, cx: &App) -> gpui_kit::Div {
    v_flex()
        .w_full()
        .min_w_0()
        .gap(design::tokens(cx).space.small)
        .child(label)
        .child(control)
}

/// One saved version in reading order. `live` is given for the current version only.
fn version_view(
    spec: &KindSpec,
    version: &RecordVersion,
    live: Option<&[LinkLive]>,
    zone: &sovra_core::LocalZone,
    cx: &App,
) -> gpui_kit::Div {
    let draft = &version.draft;
    let id = |name: &str| SharedString::from(format!("record-reading-{name}"));
    let mut view = v_flex()
        .w_full()
        .min_w_0()
        .gap(design::tokens(cx).space.medium)
        .child(reading(id("title"), spec.name_label, &draft.title, cx))
        .child(reading(id("kind"), "Kind", &draft.type_label, cx));
    let languages = version.languages.sentence();
    if !languages.is_empty() {
        view = view.child(languages);
    }
    for (slot, section) in draft.sections.iter().enumerate() {
        view = view.child(reading(
            id(&format!("section-{slot}")),
            &section.heading,
            if section.text.trim().is_empty() {
                "Nothing written yet."
            } else {
                &section.text
            },
            cx,
        ));
        if !section.beside.trim().is_empty() {
            view = view.child(reading(
                id(&format!("beside-{slot}")),
                &format!(
                    "{} — {} (beside the record, not the record)",
                    section.heading,
                    if version.languages.second.is_empty() {
                        "second language"
                    } else {
                        &version.languages.second
                    }
                ),
                &section.beside,
                cx,
            ));
        }
    }
    for (slot, (label, list)) in spec.lists.iter().zip(&draft.lists).enumerate() {
        view = view.child(reading(
            id(&format!("list-{slot}")),
            label,
            &if list.is_empty() {
                "None written.".to_owned()
            } else {
                list.join("\n")
            },
            cx,
        ));
    }
    if let Some(date) = spec.date {
        view = view.child(reading(
            id("date"),
            date.label,
            if draft.date.is_empty() {
                "No date written."
            } else {
                &draft.date
            },
            cx,
        ));
    }
    if !draft.members.is_empty() {
        let names: Vec<&str> = draft
            .members
            .iter()
            .map(|member| member.name.as_str())
            .collect();
        view = view.child(reading(
            id("members"),
            "People who can open this",
            &names.join("\n"),
            cx,
        ));
    }
    for (slot, link) in draft.links.iter().enumerate() {
        let Some(seen) = &link.seen else { continue };
        let mut words = format!(
            "When this was saved: {} ({} version(s) kept)\n{}",
            seen.status,
            seen.versions,
            seen.facts.join("\n")
        );
        if let Some(live) = live {
            words = format!("{words}\nNow: {}", links::standing(link, live).words());
        }
        view = view.child(reading(
            id(&format!("link-{slot}")),
            &format!("{}: {}", link.to.label(), seen.title),
            &words,
            cx,
        ));
    }
    for (slot, passage) in draft.passages.iter().enumerate() {
        view = view.child(reading(
            id(&format!("passage-{slot}")),
            &passage.reference,
            &passage.passage,
            cx,
        ));
    }
    if let Some(check) = &version.check {
        view = view.child(reading(
            id("check"),
            "Check before this was saved",
            &std::iter::once(check.sentence())
                .chain(check.findings.iter().cloned())
                .collect::<Vec<_>>()
                .join("\n"),
            cx,
        ));
    }
    let mut saved = format!(
        "Saved by {} · {}",
        version.saved_by.name,
        decision_time(version.saved_at, zone)
    );
    if !version.computer.is_empty() {
        saved = format!("{saved} · on {}", version.computer);
    }
    view = view.child(saved);
    if let Some(accepted) = &version.accepted {
        view = view.child(format!(
            "Accepted by {} · {}",
            accepted.by.name,
            decision_time(accepted.at, zone)
        ));
    }
    if let Some(closed) = &version.closed {
        view = view.child(format!(
            "{} · {} · {}: {}",
            spec.closed,
            closed.by.name,
            decision_time(closed.at, zone),
            closed.reason
        ));
    }
    view
}

impl Render for RecordsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.reset_reason) {
            self.close_reason
                .update(cx, |state, cx| state.set_value("", window, cx));
        }
        if let Some(settings) = self.fill_settings.take() {
            let form = &mut self.settings;
            form.revision = settings.revision;
            for (state, value) in [
                (&form.language, &settings.language),
                (&form.second_language, &settings.second_language),
                (&form.computer, &settings.computer),
            ] {
                state.update(cx, |state, cx| state.set_value(value.clone(), window, cx));
            }
            form.headings.update(cx, |state, cx| {
                state.set_value(settings.pack_headings.join("\n"), window, cx);
            });
        }
        if self.prepared.is_some() {
            self.open_form(window, cx);
        }
        let t = design::tokens(cx);
        let book = self.book(cx);
        let spec = self.spec();
        let (title, about) = if self.page == Page::Settings {
            (
                "Record settings",
                "The language that counts as your record, this computer's name, and the headings every pack uses.",
            )
        } else {
            (spec.page, spec.about)
        };
        let body = match self.page {
            Page::List => self.list(&book, cx),
            Page::Edit => self.form(cx),
            Page::Settings => self.settings(cx),
            Page::Detail => self.open(&book).map_or_else(
                || div().child(format!("Open a {} to see it here.", spec.one)),
                |record| self.detail(record, &book.live, cx),
            ),
        };
        let mut content = v_flex()
            .w_full()
            .min_w_0()
            .max_w(t.layout.reading_width)
            .mx_auto()
            .gap(t.space.medium)
            .child(record_pages(
                &self.shell,
                Some(if self.page == Page::Settings {
                    RecordPage::Settings
                } else {
                    RecordPage::Kind(self.kind)
                }),
                cx,
            ))
            .child(design::page_header(title, about, cx))
            .child("Records stay on this computer and are not sent through Groups. They are saved under the signed-in account; name-only accounts are not proof of identity.");
        if matches!(self.page, Page::Detail | Page::Edit) {
            content = content.child(
                design::button(
                    "record-back",
                    format!("Back to {}", spec.page.to_lowercase()),
                    cx,
                )
                .disabled(self.pending)
                .on_click(cx.listener(|view, _, _, cx| view.back(cx))),
            );
        }
        if let Some(confirmation) = self.confirmation {
            let (message, label) = match confirmation {
                Confirmation::Discard => (
                    "Discard the unsaved changes on this form?".to_owned(),
                    "Discard unsaved changes".to_owned(),
                ),
                Confirmation::Accept => (
                    "Accept this exact saved version as the company's plan? Check what it is tied to and its date first.".to_owned(),
                    "Confirm acceptance".to_owned(),
                ),
                Confirmation::Close => (
                    format!(
                        "{}? Its wording and history will be kept.",
                        spec.close_action
                    ),
                    format!("Confirm: {}", spec.close_action.to_lowercase()),
                ),
            };
            content = content.child(
                v_flex()
                    .id("record-confirmation")
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.small)
                    .p(t.space.medium)
                    .sovra_surface(Surface::Matte, cx)
                    .child(
                        div()
                            .id("record-confirmation-message")
                            .test_support()
                            .role(Role::Alert)
                            .aria_label(message.clone())
                            .child(message),
                    )
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap(t.space.small)
                            .child(
                                design::button("record-confirm", label, cx)
                                    .disabled(self.pending)
                                    .on_click(cx.listener(|view, _, _, cx| view.confirm(cx))),
                            )
                            .child(
                                design::button("record-keep-editing", "Go back", cx)
                                    .disabled(self.pending)
                                    .on_click(cx.listener(|view, _, _, cx| {
                                        view.confirmation = None;
                                        cx.notify();
                                    })),
                            ),
                    ),
            );
        }
        if let Some(error) = &self.error {
            content = content.child(
                div()
                    .id("record-error")
                    .role(Role::Alert)
                    .aria_label(error.clone())
                    .test_support()
                    .text_color(cx.theme().danger)
                    .child(error.clone()),
            );
        }
        if self.page == Page::Edit
            && let Some(checked) = &self.checked
        {
            content = content.child(self.clashes(checked, cx));
        }
        v_flex()
            .id("sovra-records-view")
            .test_support()
            .role(Role::ScrollView)
            .aria_label("Records")
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .p(t.space.large)
            .child(content.child(body))
    }
}
