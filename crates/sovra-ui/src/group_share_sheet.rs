//! Unified `GroupShareSheet` modal used across Chat, Artifacts, Projects, Memory,
//! Team, Skills, Schedules, and Models.
//!
//! 1. Pick any Group (disables Viewer-only groups with a `"Read-only"` caption).
//! 2. Pick Audience: Everyone, any Circle, or any 1-on-1 person (searchable, no cap).
//! 3. Preview / item-specific options (Live vs Snapshot for Projects, Note vs Doc
//!    for Chat messages, editable statement for Notes/Memories).
//! 4. `ShareRequestId`-tracked submit so concurrent shares never cross-talk.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _,
    button::ButtonVariants as _,
    h_flex,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    KeyDownEvent, MouseButton, ParentElement as _, StatefulInteractiveElement as _, Styled as _,
    Subscription, TestSupportExt as _, Window, div,
};
use sovra_core::Command;
use sovra_core::artifacts::ArtifactKind;
use sovra_core::group::{
    GroupCommand, GroupEvent, GroupId, GroupSummary, OpHash, PersonId, ShareRequestId, Space,
    Template,
};

use crate::RuntimeClient;
use crate::design::{self, SovraStyled as _, Surface, TextRole};
use crate::models_view::caption;
use crate::shell::Shell;

/// Payload prepared for sharing through the unified [`GroupShareSheet`].
#[derive(Debug, Clone)]
pub(crate) enum ShareItem {
    Note {
        label: String,
        text: String,
        about: Vec<String>,
    },
    ChatMessage {
        message_id: String,
        text: String,
        as_document: bool,
    },
    Artifact {
        title: String,
        kind: ArtifactKind,
        language: String,
        content: String,
        local_id: String,
        new_version_of: Option<OpHash>,
    },
    Template {
        label: String,
        template: Template,
    },
    Project {
        project_id: String,
        name: String,
        about: String,
        live: bool,
    },
    File {
        path: String,
        file_name: String,
        mime_type: String,
        caption: String,
    },
}

pub(crate) struct GroupShareSheet {
    open: bool,
    item: Option<ShareItem>,
    selected_group: Option<GroupId>,
    last_group: Option<GroupId>,
    selected_circle: Option<OpHash>,
    selected_person: Option<PersonId>,
    search: Entity<InputState>,
    draft: Entity<TextareaState>,
    next_request_id: u64,
    pending: Option<(ShareRequestId, String)>,
    pub(crate) toast: Option<String>,
    error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl GroupShareSheet {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search people or circles…"));
        let draft = cx.new(|cx| TextareaState::new(window, cx));
        let subscriptions = vec![
            cx.subscribe_in(&search, window, |_, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.subscribe_in(&draft, window, |_, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
        ];
        Self {
            open: false,
            item: None,
            selected_group: None,
            last_group: None,
            selected_circle: None,
            selected_person: None,
            search,
            draft,
            next_request_id: 10_000,
            pending: None,
            toast: None,
            error: None,
            _subscriptions: subscriptions,
        }
    }

    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    pub(crate) fn open_with(
        &mut self,
        item: ShareItem,
        groups: &[GroupSummary],
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) {
        let default_group = self
            .last_group
            .filter(|id| groups.iter().any(|g| g.group == *id && g.can_share))
            .or_else(|| groups.iter().find(|g| g.can_share).map(|g| g.group))
            .or_else(|| groups.first().map(|g| g.group));
        self.selected_group = default_group;
        self.selected_circle = None;
        self.selected_person = None;
        self.toast = None;
        self.error = None;
        self.search
            .update(cx, |input, cx| input.set_value("", window, cx));
        let editable = match &item {
            ShareItem::Note { text, .. } | ShareItem::ChatMessage { text, .. } => text.clone(),
            ShareItem::File { caption, .. } => caption.clone(),
            ShareItem::Project { about, .. } => about.clone(),
            ShareItem::Artifact { title, .. } => title.clone(),
            ShareItem::Template { label, .. } => label.clone(),
        };
        self.draft
            .update(cx, |area, cx| area.set_value(editable, window, cx));
        self.item = Some(item);
        self.open = true;
        cx.notify();
    }

    pub(crate) fn close(&mut self) {
        self.open = false;
        self.error = None;
    }

    pub(crate) fn apply_group_event(&mut self, event: &GroupEvent) {
        match event {
            GroupEvent::Shared {
                group_name,
                request_id,
                ..
            } if self
                .pending
                .as_ref()
                .is_some_and(|(id, _)| Some(*id) == *request_id) =>
            {
                self.pending = None;
                self.error = None;
                self.toast = Some(format!("Shared with {group_name}."));
                self.open = false;
            }
            GroupEvent::ShareFailed {
                request_id,
                problem,
                ..
            } if self
                .pending
                .as_ref()
                .is_some_and(|(id, _)| id == request_id) =>
            {
                self.pending = None;
                self.error = Some(problem.message().to_owned());
            }
            _ => {}
        }
    }

    fn alloc_id(&mut self) -> ShareRequestId {
        let id = ShareRequestId(self.next_request_id);
        self.next_request_id = self.next_request_id.wrapping_add(1).max(10_000);
        id
    }

    fn submit(shell: &mut Shell, cx: &mut Context<Shell>) {
        let my_person = shell.models().read(cx).groups.my_person();
        let groups = shell.models().read(cx).groups.groups_to_share_with();
        let Some(group_id) = shell.share_sheet.selected_group else {
            shell.share_sheet.error = Some("Choose a group first.".into());
            cx.notify();
            return;
        };
        let Some(group_summary) = groups.iter().find(|g| g.group == group_id) else {
            shell.share_sheet.error = Some("That group is no longer available.".into());
            cx.notify();
            return;
        };
        if !group_summary.can_share {
            shell.share_sheet.error = Some("You have read-only access in that group.".into());
            cx.notify();
            return;
        }
        let Some(item) = shell.share_sheet.item.clone() else {
            return;
        };
        let space = match (
            shell.share_sheet.selected_circle,
            shell.share_sheet.selected_person,
        ) {
            (Some(id), _) => Space::Department { id },
            (None, Some(person)) => my_person.map_or(Space::Group, |me| Space::pair(me, person)),
            (None, None) => Space::Group,
        };
        let draft_text = shell.share_sheet.draft.read(cx).value().trim().to_owned();
        let req = shell.share_sheet.alloc_id();
        let inner = match item {
            ShareItem::Note { about, .. } => match shell.share_sheet.selected_circle {
                Some(department) => GroupCommand::ShareInDepartment {
                    department,
                    text: draft_text,
                    about,
                },
                None => GroupCommand::Share {
                    text: draft_text,
                    about,
                    with: shell.share_sheet.selected_person,
                },
            },
            ShareItem::ChatMessage {
                message_id,
                as_document,
                ..
            } => {
                if as_document {
                    GroupCommand::ShareArtifact {
                        title: draft_text
                            .lines()
                            .next()
                            .unwrap_or("Chat reply")
                            .chars()
                            .take(60)
                            .collect(),
                        kind: ArtifactKind::Document,
                        language: String::new(),
                        content: draft_text,
                        new_version_of: None,
                        local_id: message_id,
                        with: shell.share_sheet.selected_person,
                        space: Some(space),
                        request_id: Some(req),
                    }
                } else {
                    match shell.share_sheet.selected_circle {
                        Some(department) => GroupCommand::ShareInDepartment {
                            department,
                            text: draft_text,
                            about: Vec::new(),
                        },
                        None => GroupCommand::Share {
                            text: draft_text,
                            about: Vec::new(),
                            with: shell.share_sheet.selected_person,
                        },
                    }
                }
            }
            ShareItem::Artifact {
                title,
                kind,
                language,
                content,
                local_id,
                new_version_of,
            } => GroupCommand::ShareArtifact {
                title: if draft_text.is_empty() {
                    title
                } else {
                    draft_text
                },
                kind,
                language,
                content,
                new_version_of,
                local_id,
                with: shell.share_sheet.selected_person,
                space: Some(space),
                request_id: Some(req),
            },
            ShareItem::Template { template, .. } => GroupCommand::ShareTemplate {
                template,
                with: shell.share_sheet.selected_person,
                space: Some(space),
                request_id: Some(req),
            },
            ShareItem::Project {
                project_id,
                name,
                about,
                live,
            } => {
                if live {
                    GroupCommand::ShareProjectLive {
                        project_id,
                        name,
                        about: draft_text,
                        space,
                        request_id: Some(req),
                    }
                } else {
                    GroupCommand::ShareArtifact {
                        title: name,
                        kind: ArtifactKind::Project,
                        language: sovra_core::projects::SHARED_PROJECT.into(),
                        content: if draft_text.is_empty() {
                            about
                        } else {
                            draft_text
                        },
                        new_version_of: None,
                        local_id: project_id,
                        with: shell.share_sheet.selected_person,
                        space: Some(space),
                        request_id: Some(req),
                    }
                }
            }
            ShareItem::File {
                path,
                file_name,
                mime_type,
                ..
            } => GroupCommand::ShareFile {
                path,
                file_name,
                mime_type,
                caption: draft_text,
                space,
                request_id: Some(req),
            },
        };
        let tracks_request = matches!(
            inner,
            GroupCommand::ShareArtifact { .. }
                | GroupCommand::ShareTemplate { .. }
                | GroupCommand::ShareProjectLive { .. }
                | GroupCommand::ShareFile { .. }
        );
        let group_name = group_summary.name.clone();
        let command = GroupCommand::In {
            group: group_id,
            command: Box::new(inner),
        };
        if cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Group(command))
            .is_ok()
        {
            shell.share_sheet.last_group = Some(group_id);
            if tracks_request {
                shell.share_sheet.pending = Some((req, group_name));
            } else {
                shell.share_sheet.toast = Some(format!("Shared with {group_name}."));
                shell.share_sheet.open = false;
            }
            shell.share_sheet.error = None;
        } else {
            shell.share_sheet.error = Some("Couldn't send to that group. Try again.".into());
        }
        cx.notify();
    }

    pub(crate) fn render(
        &self,
        groups: &[GroupSummary],
        cx: &mut Context<Shell>,
    ) -> Option<AnyElement> {
        if !self.open {
            return None;
        }
        let item = self.item.as_ref()?;
        let t = design::tokens(cx);
        let chosen = self
            .selected_group
            .and_then(|id| groups.iter().find(|g| g.group == id));
        let filter = self.search.read(cx).value().trim().to_lowercase();
        let title = match item {
            ShareItem::Note { label, .. } | ShareItem::Template { label, .. } => {
                format!("Share {label}")
            }
            ShareItem::ChatMessage { .. } => "Share message".to_owned(),
            ShareItem::Artifact { title, .. } => format!("Share “{title}”"),
            ShareItem::Project { name, .. } => format!("Share project “{name}”"),
            ShareItem::File { file_name, .. } => format!("Share {file_name}"),
        };
        let busy = self.pending.is_some();

        let mut body = v_flex().w_full().min_w_0().gap(t.space.medium);

        // 1. Pick Group
        body = body.child(
            v_flex()
                .gap(t.space.compact)
                .child(caption("1. Group", cx))
                .child(h_flex().flex_wrap().gap(t.space.compact).children(
                    groups.iter().enumerate().map(|(idx, group)| {
                        let id = group.group;
                        let label = if group.can_share {
                            group.name.clone()
                        } else {
                            format!("{} (Read-only)", group.name)
                        };
                        design::button(("share-sheet-group", idx), label.clone(), cx)
                            .small()
                            .min_w_0()
                            .disabled(!group.can_share)
                            .selected(self.selected_group == Some(id))
                            .when(self.selected_group == Some(id), |button| {
                                button.icon(IconName::Check)
                            })
                            .accessibility_label(format!("Share to group {label}"))
                            .on_click(cx.listener(move |shell, _, _, cx| {
                                shell.share_sheet.selected_group = Some(id);
                                shell.share_sheet.selected_circle = None;
                                shell.share_sheet.selected_person = None;
                                cx.notify();
                            }))
                    }),
                )),
        );

        // 2. Pick Audience (zero .take(4) truncation)
        if let Some(group) = chosen {
            let mut audience = v_flex()
                .gap(t.space.compact)
                .child(caption("2. Audience", cx))
                .child(
                    Input::new(&self.search)
                        .id("share-sheet-search")
                        .aria_label("Search people or circles"),
                )
                .child(
                    design::button("share-sheet-everyone", "Everyone in this group", cx)
                        .xsmall()
                        .selected(self.selected_circle.is_none() && self.selected_person.is_none())
                        .when(
                            self.selected_circle.is_none() && self.selected_person.is_none(),
                            |button| button.icon(IconName::Check),
                        )
                        .on_click(cx.listener(|shell, _, _, cx| {
                            shell.share_sheet.selected_circle = None;
                            shell.share_sheet.selected_person = None;
                            cx.notify();
                        })),
                );
            let circles: Vec<_> = group
                .circles
                .iter()
                .filter(|(_, name)| filter.is_empty() || name.to_lowercase().contains(&filter))
                .collect();
            if !circles.is_empty() {
                audience = audience.child(caption("Circles", cx)).child(
                    h_flex().flex_wrap().gap(t.space.hair).children(
                        circles.into_iter().enumerate().map(|(idx, (id, name))| {
                            let cid = *id;
                            let circle_label = format!("Circle: {name}");
                            design::button(("share-sheet-circle", idx), circle_label.clone(), cx)
                                .xsmall()
                                .min_w_0()
                                .selected(self.selected_circle == Some(cid))
                                .when(self.selected_circle == Some(cid), |button| {
                                    button.icon(IconName::Check)
                                })
                                .accessibility_label(format!("Share only with {circle_label}"))
                                .on_click(cx.listener(move |shell, _, _, cx| {
                                    shell.share_sheet.selected_circle = Some(cid);
                                    shell.share_sheet.selected_person = None;
                                    cx.notify();
                                }))
                        }),
                    ),
                );
            }
            let people: Vec<_> = group
                .others
                .iter()
                .filter(|(_, name)| filter.is_empty() || name.to_lowercase().contains(&filter))
                .collect();
            if !people.is_empty() {
                audience = audience.child(caption("Just one person", cx)).child(
                    h_flex().flex_wrap().gap(t.space.hair).children(
                        people.into_iter().enumerate().map(|(idx, (pid, name))| {
                            let person = *pid;
                            let person_label = format!("Just {name}");
                            design::button(("share-sheet-person", idx), person_label, cx)
                                .xsmall()
                                .min_w_0()
                                .selected(self.selected_person == Some(person))
                                .when(self.selected_person == Some(person), |button| {
                                    button.icon(IconName::Check)
                                })
                                .accessibility_label(format!("Share privately with {name}"))
                                .on_click(cx.listener(move |shell, _, _, cx| {
                                    shell.share_sheet.selected_person = Some(person);
                                    shell.share_sheet.selected_circle = None;
                                    cx.notify();
                                }))
                        }),
                    ),
                );
            }
            if !filter.is_empty()
                && (!group.circles.is_empty() || !group.others.is_empty())
                && !group
                    .circles
                    .iter()
                    .any(|(_, name)| name.to_lowercase().contains(&filter))
                && !group
                    .others
                    .iter()
                    .any(|(_, name)| name.to_lowercase().contains(&filter))
            {
                audience = audience.child(
                    caption("No people or circles match your search.", cx)
                        .id("share-sheet-search-empty")
                        .test_support(),
                );
            }
            body = body.child(audience);
        }

        // 3. Options / Preview
        if let ShareItem::ChatMessage { as_document, .. } = item {
            let is_doc = *as_document;
            body = body.child(
                h_flex()
                    .gap(t.space.compact)
                    .child(
                        design::button("share-sheet-as-note", "Share as Note", cx)
                            .xsmall()
                            .selected(!is_doc)
                            .on_click(cx.listener(|shell, _, _, cx| {
                                if let Some(ShareItem::ChatMessage { as_document, .. }) =
                                    &mut shell.share_sheet.item
                                {
                                    *as_document = false;
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        design::button("share-sheet-as-doc", "Share as Document", cx)
                            .xsmall()
                            .selected(is_doc)
                            .on_click(cx.listener(|shell, _, _, cx| {
                                if let Some(ShareItem::ChatMessage { as_document, .. }) =
                                    &mut shell.share_sheet.item
                                {
                                    *as_document = true;
                                }
                                cx.notify();
                            })),
                    ),
            );
        }
        if let ShareItem::Project { live, .. } = item {
            let is_live = *live;
            body = body.child(
                v_flex()
                    .gap(t.space.hair)
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap(t.space.compact)
                            .child(
                                design::button("share-sheet-project-live", "Live Sync", cx)
                                    .xsmall()
                                    .selected(is_live)
                                    .accessibility_label("Live Sync: keep changes updated automatically")
                                    .on_click(cx.listener(|shell, _, _, cx| {
                                        if let Some(ShareItem::Project { live, .. }) =
                                            &mut shell.share_sheet.item
                                        {
                                            *live = true;
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                design::button("share-sheet-project-snap", "Static Snapshot", cx)
                                    .xsmall()
                                    .selected(!is_live)
                                    .accessibility_label("Static Snapshot: send a one-time copy")
                                    .on_click(cx.listener(|shell, _, _, cx| {
                                        if let Some(ShareItem::Project { live, .. }) =
                                            &mut shell.share_sheet.item
                                        {
                                            *live = false;
                                        }
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        caption(
                            if is_live {
                                "Live Sync keeps everyone's copy updated as cards, notes, and files change."
                            } else {
                                "Static Snapshot sends a one-time copy that won't change when you edit your project."
                            },
                            cx,
                        )
                        .whitespace_normal(),
                    ),
            );
        }
        body = body.child(
            v_flex()
                .gap(t.space.hair)
                .child(caption("3. Details", cx))
                .child(Textarea::new(&self.draft).aria_label("Share details")),
        );

        if let Some(error) = &self.error {
            body = body.child(caption(error.clone(), cx).text_color(cx.theme().danger));
        }

        Some(
            design::modal_scrim("group-share-sheet", title.clone(), cx)
                .test_support()
                .on_click(cx.listener(|shell, _, _, cx| {
                    shell.share_sheet.close();
                    cx.notify();
                }))
                .on_key_down(cx.listener(|shell, event: &KeyDownEvent, _, cx| {
                    if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() {
                        shell.share_sheet.close();
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
                .child(
                    v_flex()
                        .id("group-share-sheet-panel")
                        .test_support()
                        .w_full()
                        .max_w(t.layout.modal_width)
                        .max_h_full()
                        .gap(t.space.medium)
                        .p(t.space.large)
                        .overflow_y_scroll()
                        .sovra_surface(Surface::Elevated, cx)
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            h_flex()
                                .w_full()
                                .items_center()
                                .justify_between()
                                .child(div().sovra_text(TextRole::SectionTitle, cx).child(title))
                                .child(
                                    design::button("share-sheet-close", "Cancel", cx)
                                        .ghost()
                                        .small()
                                        .accessibility_label("Cancel sharing")
                                        .on_click(cx.listener(|shell, _, _, cx| {
                                            shell.share_sheet.close();
                                            cx.notify();
                                        })),
                                ),
                        )
                        .child(body)
                        .child(
                            h_flex().justify_end().gap(t.space.small).child(
                                design::primary_button(
                                    "share-sheet-submit",
                                    if busy { "Sharing…" } else { "Share" },
                                    cx,
                                )
                                .disabled(busy || chosen.is_none_or(|g| !g.can_share))
                                .on_click(cx.listener(
                                    |shell, _, _, cx| {
                                        Self::submit(shell, cx);
                                    },
                                )),
                            ),
                        ),
                )
                .into_any_element(),
        )
    }
}
