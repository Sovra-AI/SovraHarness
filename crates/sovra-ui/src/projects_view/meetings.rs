//! Meetings stay with their project. Only a matching save acknowledgement
//! ends editing, even when the person has gone back to chat in the meantime.
use std::collections::BTreeMap;
use std::fmt::Write as _;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    Disableable as _, Sizable as _,
    button::Button,
    h_flex,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    switch::Switch,
    v_flex,
};
use gpui_kit::{
    AnyElement, App, Context, ElementId, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Role, StatefulInteractiveElement as _, Styled as _, Subscription,
    TestSupportExt as _, Window, div, prelude::FluentBuilder as _,
};
use sovra_core::projects::{
    MAX_MEETING_NOTES, MAX_MEETING_TITLE, MAX_MEETINGS, MeetingDraft, Project, ProjectCommand,
    ProjectEvent, ProjectMeeting,
};
use sovra_core::{Command, LocalZone, Timestamp};

use super::home::draft_line;
use super::parts::{self, Line, State};
use super::{PageFocus, Panel, ProjectsView, caption, fill, section_title};
use crate::RuntimeClient;
use crate::design::{self, SovraStyled as _, TextRole};
use crate::shell::PendingDelete;
use crate::widgets::record_fields::{input, textarea};

#[derive(Default)]
pub(super) struct MeetingsState {
    pub(super) picking: bool,
    drafts: BTreeMap<String, Editor>,
    next: u64,
    /// The list is asked for, though a meeting is being written.
    listing: bool,
    /// Where the meeting being written was opened, and leads back to.
    from: MeetingFrom,
}

/// Where a meeting was opened.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum MeetingFrom {
    #[default]
    Page,
    List,
    Artifacts,
}

impl MeetingsState {
    /// Lets go of what was opened and not changed.
    pub(super) fn drop_unchanged(&mut self, cx: &App) {
        self.drafts.retain(|_, editor| editor.changed(cx));
    }

    /// What the meeting being written is called, for the way back to it.
    pub(super) fn draft_name(&self, project: &str, cx: &App) -> Option<String> {
        let editor = self.drafts.get(project)?;
        let title = editor.title.read(cx).value();
        let title = title.trim();
        Some(if title.is_empty() {
            "a new meeting".to_owned()
        } else {
            title.to_owned()
        })
    }

    /// Whether one step back from here is the list of meetings.
    pub(super) fn leads_to_list(&self, project: Option<&str>) -> bool {
        self.from == MeetingFrom::List && self.writing(project)
    }

    /// Whether it is the list of artifacts.
    pub(super) fn leads_to_artifacts(&self, project: Option<&str>) -> bool {
        self.from == MeetingFrom::Artifacts && self.writing(project)
    }

    /// Whether a meeting is open here, and not the list.
    fn writing(&self, project: Option<&str>) -> bool {
        !self.listing && project.is_some_and(|project| self.drafts.contains_key(project))
    }

    /// Whether this meeting is the one being written: it already has its line.
    pub(super) fn drafting(&self, project: &str, meeting: &str) -> bool {
        self.drafts
            .get(project)
            .is_some_and(|editor| editor.id == meeting)
    }
}

struct Editor {
    id: String,
    revision: u64,
    copy_id: String,
    title: Entity<InputState>,
    notes: Entity<TextareaState>,
    /// The title and the notes as they were when it was opened.
    opened_with: (String, String),
    add_actions: bool,
    board_id: Option<String>,
    pending: Option<String>,
    _events: [Subscription; 2],
}

impl Editor {
    /// Whether the person did anything here that would be lost.
    fn changed(&self, cx: &App) -> bool {
        self.pending.is_some()
            || self.add_actions
            || self.title.read(cx).value() != self.opened_with.0
            || self.notes.read(cx).value() != self.opened_with.1
    }

    fn conflict(&self, project: &Project) -> bool {
        project.meeting(&self.id).map_or(0, |m| m.revision) != self.revision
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
        self.arrive(id);
        self.list_meetings(cx);
    }

    /// All meetings of the project, also while one of them is being written.
    pub(super) fn list_meetings(&mut self, cx: &mut Context<Self>) {
        self.meetings.drop_unchanged(cx);
        self.meetings.listing = true;
        self.meetings.from = MeetingFrom::Page;
        self.scroll.set_offset(gpui_kit::Point::default());
        self.go(Panel::Meetings, cx);
    }

    /// Goes on with the meeting that is being written.
    pub(super) fn go_on_with_meeting(&mut self, from: MeetingFrom, cx: &mut Context<Self>) {
        self.meetings.listing = false;
        self.meetings.from = from;
        self.scroll.set_offset(gpui_kit::Point::default());
        self.go(Panel::Meetings, cx);
    }

    /// Opens a meeting of a list, or a new one for `None`.
    pub(super) fn meeting_from(
        &mut self,
        from: MeetingFrom,
        id: &str,
        meeting: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.meeting_in_the_way(id, meeting, cx) {
            self.edit_meeting(id, meeting, window, cx);
        }
        self.meetings.from = from;
    }

    /// Whether another meeting is open here with words that are not saved, or
    /// `wanted` itself is. Says so when it is another one. `None` is a new one.
    pub(super) fn meeting_in_the_way(
        &mut self,
        id: &str,
        wanted: Option<&str>,
        cx: &mut Context<Self>,
    ) -> bool {
        self.meetings.drop_unchanged(cx);
        let Some(editor) = self.meetings.drafts.get(id) else {
            return false;
        };
        self.meetings.listing = false;
        self.meetings.from = MeetingFrom::Page;
        let same = wanted.map_or(editor.revision == 0, |key| editor.id == key);
        if !same {
            self.say(
                "Finish or cancel the open meeting draft first. Your notes are still here.".into(),
                cx,
            );
        }
        true
    }

    /// Opens an empty meeting to write, or the one that was being written.
    pub(super) fn new_meeting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.open_id(cx) else { return };
        self.meetings_now(&id, cx);
        let full = self.shell.upgrade().is_some_and(|shell| {
            let state = &shell.read(cx).state.projects;
            state
                .opened()
                .is_some_and(|project| project.meetings.len() >= MAX_MEETINGS)
        });
        // A full project says so on the page that is open now.
        if !self.meeting_in_the_way(&id, None, cx) && !full {
            self.focus = PageFocus::Kept;
            self.edit_meeting(&id, None, window, cx);
        }
    }

    /// The press that opens a meeting. On the project's page it is short and
    /// has only its `day`.
    pub(super) fn meeting_line(
        id: impl Into<ElementId>,
        meeting: &ProjectMeeting,
        day: Option<String>,
        zone: &LocalZone,
        cx: &App,
    ) -> Button {
        let tasks = match meeting.actions.len() {
            0 => String::new(),
            1 => " · 1 task".to_owned(),
            n => format!(" · {n} tasks"),
        };
        let meta = format!("{}{tasks}", date(zone, meeting.created_at));
        let spoken = format!("Open meeting {} · {meta}", meeting.title);
        parts::line_for(
            day.is_some(),
            id,
            spoken,
            Line {
                icon: IconName::Calendar,
                state: State::Fine,
                name: meeting.title.clone().into(),
                detail: day.unwrap_or(meta).into(),
                told: None,
            },
            cx,
        )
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
        let opened_with = existing.clone().unwrap_or_default();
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
        self.meetings.listing = false;
        self.meetings.from = MeetingFrom::Page;
        self.meetings.drafts.insert(
            id.into(),
            Editor {
                id: meeting_id.unwrap_or(&copy_id).to_owned(),
                revision,
                copy_id,
                title,
                notes,
                opened_with,
                // A detected commitment is a suggestion until the person
                // explicitly chooses to add tasks for this save.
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
            // A board that was deleted meanwhile: the tasks go to the first one,
            // which is the one that is shown as chosen.
            board_id: (editor.board_id.clone()).filter(|id| project.board_by_id(id).is_some()),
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
        let zone = self.zone(cx);
        let mut panel = v_flex()
            .id("project-meetings-panel")
            .test_support()
            .role(Role::Group)
            .aria_label(format!("Meetings for {}", project.name))
            .w_full()
            .min_w_0()
            .gap(t.space.medium);
        if let Some(editor) = self.meetings.drafts.get(&project.id)
            && !self.meetings.listing
        {
            let step = |words: &'static str, cx: &Context<Self>| {
                design::quiet_icon_button("project-overview", IconName::ChevronLeft, words, cx)
                    .on_click(cx.listener(|view, _, _, cx| view.step_back(cx)))
            };
            let back = match self.meetings.from {
                MeetingFrom::Page => Self::back(cx),
                MeetingFrom::List => step("Back to meetings", cx),
                MeetingFrom::Artifacts => step("Back to artifacts", cx),
            };
            return panel
                .child(Self::meeting_editor(project, editor, &zone, back, cx))
                .into_any_element();
        }
        let target = project.id.clone();
        let full = project.meetings.len() >= MAX_MEETINGS;
        panel = panel.child(parts::panel_head(
            Self::back(cx),
            "meetings-heading",
            "Meetings",
            vec![
                design::in_sight(design::resting(
                    design::calm_button("meeting-new", "New meeting", cx)
                        .icon(IconName::Plus)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.meeting_from(MeetingFrom::List, &target, None, window, cx);
                        })),
                    full,
                    cx,
                ))
                .into_any_element(),
            ],
            cx,
        ));
        if project.meetings.is_empty() && !self.meetings.drafts.contains_key(&project.id) {
            panel = panel.child(caption(
                "meetings-empty",
                "Choose New meeting or type “Create meeting: Weekly” in chat. Start a line with “Action:” to suggest a task. You choose which meetings add tasks.",
                cx,
            ));
        }
        if full {
            panel = panel.child(caption("meetings-full",format!("This project has reached its limit of {MAX_MEETINGS} meetings. You can still edit them."),cx));
        }
        let draft = self.meetings.draft_name(&project.id, cx).map(|name| {
            parts::row(cx).child(design::in_sight(
                draft_line("meeting-draft", name, cx).on_click(
                    cx.listener(|view, _, _, cx| view.go_on_with_meeting(MeetingFrom::List, cx)),
                ),
            ))
        });
        let mut meetings: Vec<_> = project
            .meetings
            .iter()
            .filter(|meeting| !self.meetings.drafting(&project.id, &meeting.id))
            .collect();
        meetings.sort_by_key(|m| std::cmp::Reverse(m.updated_at));
        panel
            .children(draft)
            .child(v_flex().w_full().min_w_0().gap(t.space.hair).children(
                meetings.into_iter().enumerate().map(|(index, meeting)| {
                    let (target, key) = (project.id.clone(), meeting.id.clone());
                    parts::row(cx).child(design::in_sight(
                        Self::meeting_line(("meeting-open", index), meeting, None, &zone, cx)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.meeting_from(
                                    MeetingFrom::List,
                                    &target,
                                    Some(&key),
                                    window,
                                    cx,
                                );
                            })),
                    ))
                }),
            ))
            .into_any_element()
    }

    fn meeting_editor(
        project: &Project,
        editor: &Editor,
        zone: &LocalZone,
        back: Button,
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
        let warning = "Someone saved a newer version. Save your notes as a separate meeting to keep both. This won’t add any tasks.";
        let mut form = v_flex()
            .id("meeting-editor")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .child(parts::panel_head(
                back,
                "meeting-heading",
                heading,
                Vec::new(),
                cx,
            ))
            .when_some(original, |form, m| {
                form.child(caption("meeting-date", date(zone, m.created_at), cx))
            })
            .when(conflict, |form| {
                form.child(parts::problem("meeting-conflict", warning, None, cx))
            })
            .child(parts::field(
                "Title",
                Input::new(&editor.title)
                    .id("meeting-title")
                    .aria_label("Meeting title")
                    .disabled(saving),
                cx,
            ))
            .child(parts::field(
                "Notes",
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
                cx,
            ))
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(design::in_sight(
                        design::calm_button("meeting-action", "Add action", cx)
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
                    )),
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
            "Save and add tasks"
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
                form.child(parts::problem("meeting-problem", message, None, cx))
            })
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(design::in_sight(design::resting(
                        design::action_button("meeting-save", save_label, cx).on_click(
                            cx.listener(move |view, _, _, cx| {
                                view.save_meeting(&save_id, conflict, cx);
                            }),
                        ),
                        disabled,
                        cx,
                    )))
                    .child(design::in_sight(
                        design::calm_button("meeting-cancel", cancel_label, cx)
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
                    )),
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
            1 => "Add 1 task to To do".to_owned(),
            n => format!("Add {n} tasks to To do"),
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
                let wanted = (editor.board_id.as_deref())
                    .and_then(|id| project.board_by_id(id))
                    .unwrap_or(&project.board);
                let picker = h_flex()
                    .id("meeting-boards")
                    .test_support()
                    .role(Role::Group)
                    .aria_label("Add tasks to")
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .gap(t.space.hair)
                    .child(
                        div()
                            .pr(t.space.small)
                            .sovra_text(TextRole::Detail, cx)
                            .text_color(t.text_secondary)
                            .child("Add tasks to:"),
                    )
                    .children(project.boards().enumerate().map(|(index, board)| {
                        let (id, key) = (project.id.clone(), board.id.clone());
                        design::in_sight(
                            super::board::board_choice(
                                ("meeting-board", index),
                                board,
                                board.id == wanted.id,
                                cx,
                            )
                            .disabled(editor.pending.is_some())
                            .on_click(cx.listener(
                                move |view, _, _, cx| {
                                    if let Some(editor) = view.meetings.drafts.get_mut(&id) {
                                        editor.board_id = Some(key.clone());
                                        cx.notify();
                                    }
                                },
                            )),
                        )
                    }));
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
                "Editing the notes leaves these tasks unchanged.",
                cx,
            ))
            .children(links)
            .into_any_element()
    }
}
