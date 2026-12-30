//! Meetings stay with their project. Only a matching save acknowledgement
//! ends editing, even when the person has gone back to chat in the meantime.
use std::collections::BTreeMap;
use std::fmt::Write as _;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    Disableable as _, Selectable as _, Sizable as _,
    button::ButtonVariants as _,
    h_flex,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    switch::Switch,
    v_flex,
};
use gpui_kit::{
    AnyElement, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, Window, div,
    prelude::FluentBuilder as _,
};
use sovra_core::projects::{
    MAX_MEETING_NOTES, MAX_MEETING_TITLE, MAX_MEETINGS, MeetingDraft, Project, ProjectCommand,
    ProjectEvent, ProjectMeeting,
};
use sovra_core::{Command, LocalZone, Timestamp};

use super::{PageFocus, Panel, ProjectsView, caption, fill, section_title};
use crate::RuntimeClient;
use crate::design::{self, SovraStyled as _, Surface, TextRole};
use crate::shell::PendingDelete;
use crate::widgets::record_fields::{input, textarea};

#[derive(Default)]
pub(super) struct MeetingsState {
    pub(super) picking: bool,
    drafts: BTreeMap<String, Editor>,
    next: u64,
}

impl MeetingsState {
    pub(super) fn editing(&self, id: &str) -> bool {
        self.drafts.contains_key(id)
    }
}

struct Editor {
    id: String,
    revision: u64,
    copy_id: String,
    title: Entity<InputState>,
    notes: Entity<TextareaState>,
    add_actions: bool,
    board_id: Option<String>,
    pending: Option<String>,
    _events: [Subscription; 2],
}

impl Editor {
    fn conflict(&self, project: &Project) -> bool {
        project.meeting(&self.id).map_or(0, |m| m.revision) != self.revision
    }
}

pub(super) fn count(n: usize) -> String {
    match n {
        1 => "1 meeting".into(),
        _ => format!("{n} meetings"),
    }
}

pub(super) fn date(zone: &LocalZone, at: Timestamp) -> String {
    let stamp = zone.rfc3339(at);
    let clock = stamp
        .split_once('T')
        .and_then(|(_, rest)| rest.get(..5))
        .unwrap_or_default();
    format!("{} · {clock}", zone.day_words(at))
}

impl ProjectsView {
    pub(crate) fn pick_meetings(&mut self, cx: &mut Context<Self>) {
        self.settle(cx);
        self.meetings.picking = true;
    }

    pub(crate) fn meetings_now(&mut self, id: &str, cx: &mut Context<Self>) {
        self.seen = Some(id.into());
        self.panel = Panel::Meetings;
        cx.notify();
    }

    pub(crate) fn meeting_event(&mut self, event: &ProjectEvent, cx: &mut Context<Self>) {
        let (id, meeting_id, saved) = match event {
            ProjectEvent::MeetingSaved { id, meeting_id, .. } => (id, meeting_id, true),
            ProjectEvent::MeetingSaveFailed { id, meeting_id, .. } => (id, meeting_id, false),
            _ => return,
        };
        let Some(editor) = self
            .meetings
            .drafts
            .get_mut(id)
            .filter(|e| e.pending.as_ref() == Some(meeting_id))
        else {
            return;
        };
        if saved {
            self.meetings.drafts.remove(id);
        } else {
            editor.pending = None;
        }
        if self.seen.as_ref() == Some(id) && self.panel == Panel::Meetings {
            self.scroll.set_offset(gpui_kit::Point::default());
            self.focus = PageFocus::Wanted;
        }
        cx.notify();
    }

    pub(super) fn meetings_button(
        &self,
        project: &Project,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let label = if self.meetings.drafts.contains_key(&project.id) {
            "Meetings · Draft".to_owned()
        } else if project.meetings.is_empty() {
            "Meetings".to_owned()
        } else {
            format!("Meetings ({})", project.meetings.len())
        };
        design::button("project-meetings", label, cx)
            .small()
            .ghost()
            .icon(IconName::Calendar)
            .selected(self.panel == Panel::Meetings)
            .toggled(self.panel == Panel::Meetings)
            .tooltip("Take notes and turn action items into board cards")
            .on_click(cx.listener(|view, _, _, cx| view.toggle(Panel::Meetings, cx)))
    }

    pub(super) fn edit_meeting(
        &mut self,
        id: &str,
        meeting_id: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.meetings.drafts.contains_key(id) || self.panel != Panel::Meetings {
            return;
        }
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let state = &shell.read(cx).state;
        let Some(project) = state.projects.opened().filter(|p| p.id == id) else {
            return;
        };
        let original = meeting_id.and_then(|key| project.meeting(key));
        if meeting_id.is_some() && original.is_none() {
            return;
        }
        // A new ID is stable across retries. An edit also reserves a distinct
        // ID for the explicit "Save a copy" path after a concurrent phone edit.
        self.meetings.next += 1;
        let copy_id = format!(
            "meeting-{}-{}",
            state.fresh_project_id(),
            self.meetings.next
        );
        let revision = original.map_or(0, |m| m.revision);
        let existing = original.map(|m| (m.title.clone(), m.notes.clone()));
        let title = input("", window, cx);
        let notes = textarea(
            existing.as_ref().map_or("", |(_, notes)| notes.as_str()),
            window,
            cx,
        );
        title.update(cx, |state, cx| {
            if let Some((name, _)) = existing {
                fill(state, name, window, cx);
            }
            state.focus(window, cx);
        });
        let details = notes.clone();
        let events = [
            cx.subscribe_in(
                &title,
                window,
                move |_, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter { .. } => {
                        details.update(cx, |notes, cx| notes.focus(window, cx));
                    }
                    _ => {}
                },
            ),
            cx.subscribe_in(&notes, window, |_, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
        ];
        self.meetings.drafts.insert(
            id.into(),
            Editor {
                id: meeting_id.unwrap_or(&copy_id).to_owned(),
                revision,
                copy_id,
                title,
                notes,
                // A detected commitment is a suggestion until the person
                // explicitly chooses to add cards for this save.
                add_actions: false,
                board_id: None,
                pending: None,
                _events: events,
            },
        );
        self.scroll.set_offset(gpui_kit::Point::default());
        shell.update(cx, |shell, _| shell.state.projects.notice = None);
        cx.notify();
    }

    fn save_meeting(&mut self, id: &str, copy: bool, cx: &mut Context<Self>) {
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
        let Some(editor) = self
            .meetings
            .drafts
            .get_mut(id)
            .filter(|e| e.pending.is_none())
        else {
            return;
        };
        if self.panel != Panel::Meetings || editor.conflict(project) != copy {
            return;
        }
        let meeting = MeetingDraft {
            id: if copy {
                editor.copy_id.clone()
            } else {
                editor.id.clone()
            },
            revision: if copy { 0 } else { editor.revision },
            title: editor.title.read(cx).value().trim().to_owned(),
            notes: editor.notes.read(cx).value().to_string(),
            add_actions: !copy && editor.add_actions,
            board_id: editor.board_id.clone(),
        };
        let key = meeting.id.clone();
        let command = ProjectCommand::SaveMeeting {
            id: id.into(),
            meeting,
        };
        if cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Projects(command))
            .is_ok()
        {
            editor.pending = Some(key);
            shell.update(cx, |shell, _| shell.state.projects.notice = None);
            cx.notify();
        } else {
            self.say(
                "I couldn’t save this meeting. Your notes are still here. Try again.".into(),
                cx,
            );
        }
    }

    pub(super) fn meetings_panel(&self, project: &Project, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let zone = self
            .shell
            .upgrade()
            .map_or_else(LocalZone::utc, |s| s.read(cx).state.local_zone_or_utc());
        let mut panel = v_flex()
            .id("project-meetings-panel")
            .test_support()
            .role(Role::Group)
            .aria_label(format!("Meetings for {}", project.name))
            .w_full()
            .min_w_0()
            .gap(t.space.medium);
        if let Some(editor) = self.meetings.drafts.get(&project.id) {
            return panel
                .child(Self::meeting_editor(project, editor, &zone, cx))
                .into_any_element();
        }
        let target = project.id.clone();
        let full = project.meetings.len() >= MAX_MEETINGS;
        panel = panel.child(
            h_flex()
                .w_full()
                .flex_wrap()
                .gap(t.space.small)
                .child(section_title("meetings-heading", "Meetings", cx))
                .child(
                    design::primary_button("meeting-new", "New meeting", cx)
                        .icon(IconName::Plus)
                        .disabled(full)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.edit_meeting(&target, None, window, cx);
                        })),
                ),
        );
        if project.meetings.is_empty() {
            panel = panel.child(caption(
                "meetings-empty",
                "Choose New meeting or type “Create meeting: Weekly” in chat. Start a line with “Action:” to suggest a task. You choose which meetings add cards.",
                cx,
            ));
        }
        if full {
            panel = panel.child(caption("meetings-full",format!("This project has reached its limit of {MAX_MEETINGS} meetings. You can still edit them."),cx));
        }
        let mut meetings: Vec<_> = project.meetings.iter().collect();
        meetings.sort_by_key(|m| std::cmp::Reverse(m.updated_at));
        panel
            .children(meetings.into_iter().enumerate().map(|(index, m)| {
                let target = project.id.clone();
                let key = m.id.clone();
                let mut meta = date(&zone, m.created_at);
                match m.actions.len() {
                    0 => {}
                    1 => meta.push_str(" · 1 card"),
                    n => {
                        let _ = write!(meta, " · {n} cards");
                    }
                }
                design::button(("meeting-open", index), "", cx)
                    .ghost()
                    .w_full()
                    .h_auto()
                    .p(t.space.medium)
                    .justify_start()
                    .sovra_surface(Surface::Matte, cx)
                    .accessibility_label(format!("Open meeting {} · {meta}", m.title))
                    .child(
                        v_flex()
                            .min_w_0()
                            .flex_1()
                            .items_start()
                            .gap(t.space.hair)
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_left()
                                    .sovra_text(TextRole::Body, cx)
                                    .child(m.title.clone()),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .whitespace_normal()
                                    .text_left()
                                    .sovra_text(TextRole::Caption, cx)
                                    .text_color(t.text_secondary)
                                    .child(design::paragraph(meta)),
                            ),
                    )
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.edit_meeting(&target, Some(&key), window, cx);
                    }))
            }))
            .into_any_element()
    }

    fn meeting_editor(
        project: &Project,
        editor: &Editor,
        zone: &LocalZone,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let saving = editor.pending.is_some();
        let original = project.meeting(&editor.id);
        let conflict = editor.conflict(project) && !saving;
        let title = editor.title.read(cx).value();
        let notes = editor.notes.read(cx).value();
        let changed = original.map_or_else(
            || !title.is_empty() || !notes.is_empty(),
            |m| title != m.title || notes != m.notes,
        );
        let problem = if title.trim().chars().count() > MAX_MEETING_TITLE {
            Some(format!(
                "Shorten the title to {MAX_MEETING_TITLE} characters or fewer."
            ))
        } else if notes.len() > MAX_MEETING_NOTES {
            Some("These notes are too long. Keep the rest in a second meeting.".to_owned())
        } else {
            None
        };
        let heading = if editor.revision == 0 {
            "New meeting"
        } else {
            "Meeting notes"
        };
        let warning = "Someone saved a newer version. Save your notes as a separate meeting to keep both. This won’t add any cards.";
        let mut form = v_flex()
            .id("meeting-editor")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .p(t.space.medium)
            .sovra_surface(Surface::Matte, cx)
            .child(section_title("meeting-heading", heading, cx))
            .when_some(original, |form, m| {
                form.child(caption("meeting-date", date(zone, m.created_at), cx))
            })
            .when(conflict, |form| {
                form.child(caption("meeting-conflict", warning, cx))
            })
            .child("Meeting title")
            .child(
                Input::new(&editor.title)
                    .id("meeting-title")
                    .aria_label("Meeting title")
                    .disabled(saving),
            )
            .child("Notes")
            .child(
                div()
                    .id("meeting-notes")
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .child(
                        Textarea::new(&editor.notes)
                            .aria_label("Meeting notes")
                            .disabled(saving),
                    ),
            )
            .child(
                h_flex().w_full().flex_wrap().gap(t.space.small).child(
                    design::button("meeting-action", "Add action", cx)
                        .small()
                        .icon(IconName::Plus)
                        .disabled(saving)
                        .on_click({
                            let notes = editor.notes.clone();
                            move |_, window, cx| {
                                notes.update(cx, |input, cx| {
                                    let value = input.value();
                                    let end = value.len();
                                    input.set_selected_range(end..end, cx);
                                    let prefix = if value.is_empty() || value.ends_with('\n') {
                                        "Action: "
                                    } else {
                                        "\nAction: "
                                    };
                                    input.insert(prefix, window, cx);
                                    input.focus(window, cx);
                                });
                            }
                        }),
                ),
            );
        let pending = project.pending_meeting_actions(&editor.id, &notes);
        if !conflict {
            form = form.child(Self::meeting_preview(project, editor, &pending, cx));
        }
        let save_label = if saving {
            "Saving…"
        } else if conflict {
            "Save a copy"
        } else if editor.add_actions && !pending.is_empty() {
            "Save & add cards"
        } else {
            "Save meeting"
        };
        let save_id = project.id.clone();
        let cancel_id = project.id.clone();
        let discard = format!("meeting-draft:{}:{}", project.id, editor.id);
        let cancel_label = if !changed {
            "Back"
        } else if PendingDelete::is(cx, &discard) {
            "Discard notes?"
        } else {
            "Cancel"
        };
        let disabled = saving || title.trim().is_empty() || problem.is_some();
        form = form
            .when_some(problem, |form, message| {
                form.child(caption("meeting-problem", message, cx))
            })
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        design::primary_button("meeting-save", save_label, cx)
                            .disabled(disabled)
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.save_meeting(&save_id, conflict, cx);
                            })),
                    )
                    .child(
                        design::button("meeting-cancel", cancel_label, cx)
                            .disabled(saving)
                            .on_click(cx.listener(move |view, _, _, cx| {
                                if changed
                                    && !view.shell.upgrade().is_some_and(|shell| {
                                        shell.update(cx, |shell, cx| {
                                            shell.confirm_delete(discard.clone(), cx)
                                        })
                                    })
                                {
                                    return;
                                }
                                view.meetings.drafts.remove(&cancel_id);
                                view.focus = PageFocus::Wanted;
                                view.scroll.set_offset(gpui_kit::Point::default());
                                cx.notify();
                            })),
                    ),
            );
        if let Some(meeting) = original.filter(|m| !m.actions.is_empty() && !conflict) {
            form = form.child(Self::linked_actions(project, meeting, cx));
        }
        form.into_any_element()
    }

    fn meeting_preview(
        project: &Project,
        editor: &Editor,
        actions: &[String],
        cx: &Context<Self>,
    ) -> AnyElement {
        if actions.is_empty() {
            return caption(
                "meeting-help",
                "Try “Action: Check the quote tomorrow at 9am” on its own line. New tasks will appear here before you save.",
                cx,
            );
        }
        let t = design::tokens(cx);
        let target = project.id.clone();
        let label = match actions.len() {
            1 => "Add 1 card to To do".to_owned(),
            n => format!("Add {n} cards to To do"),
        };
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.small)
                    .child(
                        Switch::new("meeting-add-cards")
                            .small()
                            .accessibility_label(label.clone())
                            .checked(editor.add_actions)
                            .disabled(editor.pending.is_some())
                            .on_click(cx.listener(move |view, on: &bool, _, cx| {
                                if let Some(editor) = view.meetings.drafts.get_mut(&target) {
                                    editor.add_actions = *on;
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .child(design::paragraph(label)),
                    ),
            )
            .children(actions.iter().enumerate().map(|(index, title)| {
                div()
                    .id(("meeting-preview", index))
                    .test_support()
                    .role(Role::Note)
                    .aria_label(title.clone())
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .child(design::paragraph(format!("• {title}")))
            }))
            .when(editor.add_actions && project.board_count() > 1, |panel| {
                let selected_board = editor.board_id.as_deref().unwrap_or(&project.board.id);
                let mut picker = h_flex()
                    .id("meeting-board-picker")
                    .test_support()
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .gap(t.space.compact)
                    .child(
                        div()
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(t.text_secondary)
                            .child("Add cards to:"),
                    );
                for (index, board) in project.boards().enumerate() {
                    let chosen = board.id == selected_board;
                    let pid = project.id.clone();
                    let bid = board.id.clone();
                    let tone =
                        t.tiles.categories[board.color_index as usize % t.tiles.categories.len()];
                    picker = picker.child(
                        design::button(("meeting-board-choice", index), board.name.clone(), cx)
                            .xsmall()
                            .selected(chosen)
                            .toggled(chosen)
                            .child(
                                div()
                                    .w(t.space.small)
                                    .h(t.space.small)
                                    .rounded(t.radius.pill)
                                    .bg(tone.foreground),
                            )
                            .on_click(cx.listener(move |view, _, _, cx| {
                                if let Some(ed) = view.meetings.drafts.get_mut(&pid) {
                                    ed.board_id = Some(bid.clone());
                                    cx.notify();
                                }
                            })),
                    );
                }
                panel.child(picker)
            })
            .into_any_element()
    }

    fn linked_actions(
        project: &Project,
        meeting: &ProjectMeeting,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let links = meeting.actions.iter().filter_map(|action| {
            let (board, card) = project.find_card(action.card_id)?;
            let status = if card.archived {
                "Archived"
            } else {
                card.column.label()
            };
            let mut text = if project.board_count() > 1 {
                format!("{} · {status} · {}", board.name, card.title)
            } else {
                format!("{status} · {}", card.title)
            };
            if !card.archived
                && card.column != sovra_core::projects::BoardColumn::Done
                && let Some(at) = card.reminder
            {
                let _ = write!(text, " · {}", super::board::reminder_text(at));
            }
            Some(
                div()
                    .id(("meeting-card", card.id))
                    .test_support()
                    .role(Role::Note)
                    .aria_label(text.clone())
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .child(design::paragraph(text)),
            )
        });
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .mt(t.space.medium)
            .child(section_title("meeting-linked", "Already on the board", cx))
            .child(caption(
                "meeting-linked-help",
                "Editing the notes leaves these cards unchanged.",
                cx,
            ))
            .children(links)
            .into_any_element()
    }
}
