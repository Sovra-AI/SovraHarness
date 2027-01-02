//! Unified `GroupShareSheet` modal used across Chat, Artifacts, Projects, Memory,
//! Team, Skills, Schedules, and Models.
//!
//! 1. Pick any Group (disables Viewer-only groups with a `"Read-only"` caption). With
//!    more than one, none is picked for the person unless it is certain
//!    ([`GroupsView::certain_group`]), and the steps below wait for the choice.
//! 2. Pick Audience: Everyone, any Circle, or any 1-on-1 person (searchable, no cap).
//! 3. Preview / item-specific options (Live vs Snapshot for Projects, Note vs Doc
//!    for Chat messages, editable statement for Notes/Memories). A live project shows
//!    what [`sovra_core::projects::live::changes`] sends, and nothing else. A group the
//!    project may not be shared with is refused as soon as it is chosen, and the button
//!    then opens the one-time copy for it.
//! 4. Say so when the chosen people may not have seen what something was written with
//!    ([`ShareTo::have_not_seen`]). It stays the person's decision: the button then says
//!    that it shares anyway.
//! 5. `ShareRequestId`-tracked submit so concurrent shares never cross-talk.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _,
    button::ButtonVariants as _,
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    KeyDownEvent, MouseButton, ParentElement as _, Role, StatefulInteractiveElement as _,
    Styled as _, Subscription, TestSupportExt as _, Window, div,
};
use sovra_core::Command;
use sovra_core::artifacts::ArtifactKind;
use sovra_core::chat_group::{FromGroup, ShareTo, Who};
use sovra_core::group::{
    GroupCommand, GroupEvent, GroupId, GroupSummary, GroupsView, OpHash, PersonId, ShareRequestId,
    Space, Template,
};
use sovra_core::projects::{LiveChoice, LivePreview, NotFor, ProjectBook, live};

use crate::RuntimeClient;
use crate::design::{self, SovraStyled as _, Surface, TextRole};
use crate::models_view::caption;
use crate::shell::Shell;

const CHOOSE_A_GROUP: &str = "Choose a group first. Nothing is sent before you press Share.";
const ONLY_READS: &str = "You can only read in these groups. Ask an admin to let you share.";
const WHO_IN_THAT_GROUP: &str =
    "Sovra can't tell yet who you are in that group. Open the group once, then try again.";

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
        /// The group whose words it can hold, as for every item that has this.
        from: Option<FromGroup>,
    },
    Artifact {
        title: String,
        kind: ArtifactKind,
        language: String,
        content: String,
        local_id: String,
        new_version_of: Option<OpHash>,
        from: Option<FromGroup>,
    },
    Template {
        label: String,
        template: Template,
        from: Option<FromGroup>,
    },
    Project {
        project_id: String,
        name: String,
        about: String,
        live: bool,
        /// Of the instructions, which a one-time copy takes along.
        from: Option<FromGroup>,
    },
    File {
        path: String,
        file_name: String,
        mime_type: String,
        caption: String,
    },
}

impl ShareItem {
    /// What it can hold of a group. What a live project sends is decided text by text.
    fn from_group(&self) -> Option<FromGroup> {
        match self {
            Self::ChatMessage { from, .. }
            | Self::Artifact { from, .. }
            | Self::Template { from, .. }
            | Self::Project {
                from, live: false, ..
            } => *from,
            Self::Note { .. } | Self::Project { live: true, .. } | Self::File { .. } => None,
        }
    }
}

pub(crate) struct GroupShareSheet {
    open: bool,
    item: Option<ShareItem>,
    selected_group: Option<GroupId>,
    selected_circle: Option<OpHash>,
    selected_person: Option<PersonId>,
    search: Entity<InputState>,
    draft: Entity<TextareaState>,
    next_request_id: u64,
    /// The share that is on its way, and what to say once the group has taken it.
    pending: Option<(ShareRequestId, String)>,
    /// What the person ticked for a live project. Until then the ticks show what goes
    /// to the chosen people already, which at first is neither.
    live_choice: Option<LiveChoice>,
    live_details: bool,
    pub(crate) toast: Option<String>,
    error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

/// A live project as it would be shared with the chosen people now.
pub(crate) struct LiveShare {
    revision: u64,
    /// It is shared with them already.
    shared: bool,
    had: LiveChoice,
    choice: LiveChoice,
    preview: LivePreview,
    meetings: usize,
    archived: usize,
    /// How many things others wrote for other people, which these people do not get.
    held_back: usize,
    /// Sharing it now makes it a project for this one group.
    first_group: bool,
    not_sent: &'static str,
}

impl LiveShare {
    fn nothing_new(&self) -> bool {
        self.shared && self.had == self.choice && self.preview == LivePreview::default()
    }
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
            selected_circle: None,
            selected_person: None,
            search,
            draft,
            next_request_id: 10_000,
            pending: None,
            live_choice: None,
            live_details: false,
            toast: None,
            error: None,
            _subscriptions: subscriptions,
        }
    }

    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    /// `certain_group` is the one the item is for, or the only one there is. Without it
    /// the person chooses: see [`GroupsView::certain_group`].
    pub(crate) fn open_with(
        &mut self,
        item: ShareItem,
        certain_group: Option<GroupId>,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) {
        self.choose_group(certain_group);
        self.live_details = false;
        self.toast = None;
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

    /// As [`Self::open_with`], for the people the person chose already.
    pub(crate) fn open_for(
        &mut self,
        item: ShareItem,
        to: Option<ShareTo>,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) {
        self.open_with(item, to.map(|to| to.group), window, cx);
        match to.map(|to| to.who) {
            Some(Who::Circle(circle)) => self.selected_circle = Some(circle),
            Some(Who::Person(person)) => self.selected_person = Some(person),
            Some(Who::Everyone) | None => {}
        }
    }

    /// Everyone in `group`. Nobody who was chosen in another group stays chosen, and a
    /// tick was for the people chosen before.
    fn choose_group(&mut self, group: Option<GroupId>) {
        self.selected_group = group;
        self.selected_circle = None;
        self.selected_person = None;
        self.live_choice = None;
        self.error = None;
    }

    pub(crate) fn close(&mut self) {
        self.open = false;
        self.error = None;
    }

    pub(crate) fn apply_group_event(&mut self, event: &GroupEvent) {
        match event {
            GroupEvent::Shared { request_id, .. }
                if self
                    .pending
                    .as_ref()
                    .is_some_and(|(id, _)| Some(*id) == *request_id) =>
            {
                self.toast = self.pending.take().map(|(_, words)| words);
                self.error = None;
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

    /// Exactly the people who are chosen, or nobody. Everyone has another ID in each
    /// group, so the group on screen cannot say who this is in another one.
    fn space(&self, groups: &GroupsView) -> Option<Space> {
        if let Some(id) = self.selected_circle {
            return Some(Space::Department { id });
        }
        let Some(person) = self.selected_person else {
            return Some(Space::Group);
        };
        let group = self.selected_group?;
        let me = (groups.project_groups.iter())
            .find(|known| known.audience.id == group)
            .map(|known| known.audience.person)
            .or_else(|| {
                let shown = groups.group.as_ref().is_some_and(|g| g.group == group);
                shown.then(|| groups.my_person()).flatten()
            })?;
        Some(Space::pair(me, person))
    }

    /// What to say when the chosen people in `group` may not have seen what `item` was
    /// written with, and the name to put on the button then.
    fn not_seen(
        &self,
        item: &ShareItem,
        group: &GroupSummary,
        groups: &[GroupSummary],
    ) -> Option<(String, String)> {
        let (who, name) = if let Some(circle) = self.selected_circle {
            let known = group.circles.iter().find(|(id, _)| *id == circle);
            (
                Who::Circle(circle),
                known.map_or("That circle", |(_, name)| name),
            )
        } else if let Some(person) = self.selected_person {
            let known = group.others.iter().find(|(id, _)| *id == person);
            (
                Who::Person(person),
                known.map_or("That person", |(_, name)| name),
            )
        } else {
            (Who::Everyone, group.name.as_str())
        };
        let to = ShareTo {
            group: group.group,
            who,
        };
        let named = groups.iter().map(|group| (group.group, &*group.name));
        let why = to.have_not_seen(item.from_group(), name, named)?;
        Some((format!("This was {why}"), name.to_owned()))
    }

    /// What sharing the live project on this sheet would send now, or why the chosen
    /// group cannot get it.
    pub(crate) fn live(
        &self,
        book: &ProjectBook,
        groups: &GroupsView,
    ) -> Option<Result<LiveShare, String>> {
        let Some(ShareItem::Project {
            project_id,
            live: true,
            ..
        }) = &self.item
        else {
            return None;
        };
        let project = book.get(project_id).filter(|project| project.is_active())?;
        let group = self.selected_group?;
        if let Some(why) = project.not_for(group) {
            let known = groups.groups_to_share_with();
            let name = match why {
                NotFor::For(other) => (known.iter().find(|known| known.group == other))
                    .map(|known| known.name.as_str()),
                NotFor::Unknown | NotFor::TwoGroups => None,
            };
            return Some(Err(why.reason(name)));
        }
        let space = self.space(groups)?;
        let before = project.place_in(&group, &space);
        let had = before.map(|place| place.choice).unwrap_or_default();
        let choice = self.live_choice.unwrap_or(had);
        // Which computer this is only goes into names nobody reads.
        let mut place = before.map_or_else(|| project.new_place(group, space, ""), Clone::clone);
        place.choice = choice;
        let there = (groups.live_projects.iter()).find(|there| {
            groups.group.as_ref().is_some_and(|g| g.group == group)
                && there.space == space
                && there.project_uid == place.project_uid
        });
        let items = live::newly_shared(project, before, choice, there);
        Some(Ok(LiveShare {
            revision: project.revision,
            shared: before.is_some(),
            had,
            choice,
            preview: LivePreview::of(&live::changes(project, &place, &items, there)),
            meetings: project.meetings.len(),
            archived: (project.board.cards.iter())
                .filter(|card| card.archived)
                .count(),
            held_back: live::held_back(project, &place, there),
            first_group: project.its_group().is_none(),
            not_sent: live::stays_here(project),
        }))
    }

    fn submit(shell: &mut Shell, cx: &mut Context<Shell>) {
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
        let Some(space) = (shell.share_sheet).space(&shell.models().read(cx).groups) else {
            shell.share_sheet.error = Some(WHO_IN_THAT_GROUP.into());
            cx.notify();
            return;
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
                from: _,
            } => GroupCommand::ShareArtifact {
                title: if draft_text.is_empty() {
                    title
                } else {
                    draft_text
                },
                kind,
                language,
                content,
                // A new version goes to everyone who has the one before, whoever is chosen
                // here. For others this is a copy of its own.
                new_version_of: new_version_of.filter(|before| {
                    (shell.models().read(cx).groups.artifacts.iter())
                        .any(|shared| shared.id == *before && shared.space == space)
                }),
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
                from: _,
            } => {
                if live {
                    let shown = (shell.share_sheet)
                        .live(&shell.state.projects.book, &shell.models().read(cx).groups);
                    let shown = match shown {
                        Some(Ok(shown)) => shown,
                        refused => {
                            let why = refused.and_then(Result::err);
                            shell.share_sheet.error = Some(
                                why.unwrap_or_else(|| "This project is no longer here.".into()),
                            );
                            cx.notify();
                            return;
                        }
                    };
                    GroupCommand::ShareProjectLive {
                        project_id,
                        space,
                        choice: shown.choice,
                        reviewed: Some(shown.revision),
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
        // Nobody else has it yet: it waits for their computers.
        let done = if matches!(inner, GroupCommand::ShareProjectLive { .. }) {
            format!("Live in {group_name} now. People there get it when their Sovra is open.")
        } else {
            format!("Shared with {group_name}.")
        };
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
            if tracks_request {
                shell.share_sheet.pending = Some((req, done));
            } else {
                shell.share_sheet.toast = Some(done);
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
        live_share: Option<&Result<LiveShare, String>>,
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
        // Said as soon as the group is chosen. Nothing below it would lead anywhere.
        let refused = (live_share.and_then(|live| live.as_ref().err())).zip(chosen);
        let not_seen = chosen.and_then(|group| self.not_seen(item, group, groups));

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
                            .toggled(self.selected_group == Some(id))
                            .when(self.selected_group == Some(id), |button| {
                                button.icon(IconName::Check)
                            })
                            .accessibility_label(format!("Share to group {label}"))
                            .on_click(cx.listener(move |shell, _, _, cx| {
                                shell.share_sheet.choose_group(Some(id));
                                cx.notify();
                            }))
                    }),
                )),
        );

        let to_choose = chosen.is_none();
        if to_choose {
            let words = if groups.iter().any(|group| group.can_share) {
                CHOOSE_A_GROUP
            } else {
                ONLY_READS
            };
            body = body.child(
                div()
                    .id("share-sheet-choose-group")
                    .test_support()
                    .role(Role::Note)
                    .aria_label(words)
                    .w_full()
                    .min_w_0()
                    .sovra_text(TextRole::Detail, cx)
                    .child(design::paragraph(words)),
            );
        }

        if let Some((why, group)) = refused {
            let words = format!(
                "{why} You can send {} a one-time copy instead. You read exactly what goes \
                 before it is sent.",
                group.name
            );
            body = body.child(Self::alert("share-sheet-not-for-group", words, cx));
        }

        // 2. Pick Audience (zero .take(4) truncation)
        if let Some(group) = chosen.filter(|_| refused.is_none()) {
            let everyone = self.selected_circle.is_none() && self.selected_person.is_none();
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
                        .selected(everyone)
                        .toggled(everyone)
                        .when(everyone, |button| button.icon(IconName::Check))
                        .on_click(cx.listener(|shell, _, _, cx| {
                            shell.share_sheet.selected_circle = None;
                            shell.share_sheet.selected_person = None;
                            shell.share_sheet.live_choice = None;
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
                                .toggled(self.selected_circle == Some(cid))
                                .when(self.selected_circle == Some(cid), |button| {
                                    button.icon(IconName::Check)
                                })
                                .accessibility_label(format!("Share only with {circle_label}"))
                                .on_click(cx.listener(move |shell, _, _, cx| {
                                    shell.share_sheet.selected_circle = Some(cid);
                                    shell.share_sheet.selected_person = None;
                                    shell.share_sheet.live_choice = None;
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
                                .toggled(self.selected_person == Some(person))
                                .when(self.selected_person == Some(person), |button| {
                                    button.icon(IconName::Check)
                                })
                                .accessibility_label(format!("Share privately with {name}"))
                                .on_click(cx.listener(move |shell, _, _, cx| {
                                    shell.share_sheet.selected_person = Some(person);
                                    shell.share_sheet.selected_circle = None;
                                    shell.share_sheet.live_choice = None;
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
        if let ShareItem::ChatMessage { as_document, .. } = item
            && !to_choose
        {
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
        if let ShareItem::Project { live, .. } = item
            && !to_choose
            && refused.is_none()
        {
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
                                    .accessibility_label("Live Sync: changes you make later are sent too")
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
                                "Live Sync also sends what you change here later. Others find it in this group and bring their own copy up to date there."
                            } else {
                                "Static Snapshot sends a one-time copy that won't change when you edit your project."
                            },
                            cx,
                        )
                        .whitespace_normal(),
                    ),
            );
        }
        let is_live = matches!(item, ShareItem::Project { live: true, .. });
        body = match live_share {
            _ if to_choose => body,
            _ if !is_live => body.child(
                v_flex()
                    .id("share-sheet-details")
                    .test_support()
                    .gap(t.space.hair)
                    .child(caption("3. Details", cx))
                    .child(Textarea::new(&self.draft).aria_label("Share details")),
            ),
            Some(Ok(live_share)) => {
                let name = chosen.map_or("this group", |group| group.name.as_str());
                body.child(self.what_is_sent(live_share, name, cx))
            }
            Some(Err(_)) => body,
            None => {
                let why = if self.selected_person.is_some() {
                    WHO_IN_THAT_GROUP
                } else {
                    "This project is no longer here."
                };
                body.child(
                    caption(why, cx)
                        .id("share-sheet-live-unknown")
                        .test_support()
                        .role(Role::Note)
                        .aria_label(why)
                        .whitespace_normal(),
                )
            }
        };
        let nothing_to_share = is_live
            && !live_share.is_some_and(|live| live.as_ref().is_ok_and(|live| !live.nothing_new()));

        // The last thing above the button, which says that it shares anyway.
        if let Some((words, _)) = &not_seen {
            body = body.child(Self::alert("share-sheet-not-seen", words.clone(), cx));
        }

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
                            h_flex()
                                .justify_end()
                                .gap(t.space.small)
                                .child(match refused {
                                    Some((_, group)) => design::primary_button(
                                        "share-sheet-copy-instead",
                                        "Send a one-time copy",
                                        cx,
                                    )
                                    .accessibility_label(format!(
                                        "Send {} a one-time copy",
                                        group.name
                                    ))
                                    .on_click(cx.listener(|shell, _, _, cx| {
                                        Self::copy_instead(shell, cx);
                                    })),
                                    None => design::primary_button(
                                        "share-sheet-submit",
                                        match not_seen {
                                            _ if busy => "Sharing…".to_owned(),
                                            Some((_, name)) => {
                                                format!("Share with {name} anyway")
                                            }
                                            None => "Share".to_owned(),
                                        },
                                        cx,
                                    )
                                    .disabled(
                                        busy || nothing_to_share
                                            || chosen.is_none_or(|g| !g.can_share),
                                    )
                                    .on_click(cx.listener(|shell, _, _, cx| {
                                        Self::submit(shell, cx);
                                    })),
                                }),
                        ),
                )
                .into_any_element(),
        )
    }

    /// Goes on to the one-time copy of this project for the chosen group, where the exact
    /// text is shown before it is sent.
    fn copy_instead(shell: &mut Shell, cx: &mut Context<Shell>) {
        let sheet = &mut shell.share_sheet;
        let (Some(ShareItem::Project { project_id, .. }), Some(group)) =
            (sheet.item.clone(), sheet.selected_group)
        else {
            return;
        };
        sheet.close();
        shell.copy_project_to(project_id, group, cx);
        cx.notify();
    }

    /// The summary, the two ticks and, when asked for, every title that goes.
    fn what_is_sent(&self, live: &LiveShare, group: &str, cx: &mut Context<Shell>) -> AnyElement {
        let t = design::tokens(cx);
        let choice = live.choice;
        let summary = match live.preview.in_words() {
            Some(words) if live.shared => {
                format!("Already shared with these people. Will also send: {words}.")
            }
            Some(words) => format!("Will send: {words}."),
            None if live.shared => {
                "Already shared with these people. What you change later follows by itself."
                    .to_owned()
            }
            None => "This group has all of it already. What you change later follows by itself."
                .to_owned(),
        };
        let nothing = live.preview == LivePreview::default();
        let tick = |id: &'static str, words: String, on: bool| {
            Checkbox::new(id).cursor_pointer().label(words).checked(on)
        };
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .child(caption("3. What will be sent", cx))
            .child(
                div()
                    .id("share-sheet-live-summary")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(summary.clone())
                    .w_full()
                    .min_w_0()
                    .sovra_text(TextRole::Detail, cx)
                    .child(design::paragraph(summary)),
            )
            .when(live.held_back > 0, |part| {
                let words = if live.held_back == 1 {
                    "1 thing stays here, because somebody else wrote it for other people. \
                     Change it yourself to send it."
                        .to_owned()
                } else {
                    format!(
                        "{} things stay here, because others wrote them for other people. \
                         Change one yourself to send it.",
                        live.held_back
                    )
                };
                part.child(Self::note("share-sheet-live-held-back", words, cx))
            })
            .when(live.first_group, |part| {
                let words = format!(
                    "A project is for one group at most. Once you share it, this one is for \
                     {group} only. You can still send other groups a one-time copy."
                );
                part.child(Self::note("share-sheet-live-one-group", words, cx))
            })
            .child(
                tick(
                    "share-sheet-live-meetings",
                    format!("Meetings with their notes ({})", live.meetings),
                    choice.meetings,
                )
                .on_click(cx.listener(move |shell, on: &bool, _, cx| {
                    shell.share_sheet.live_choice = Some(LiveChoice {
                        meetings: *on,
                        ..choice
                    });
                    cx.notify();
                })),
            )
            .child(
                tick(
                    "share-sheet-live-archived",
                    format!("Archived tasks ({})", live.archived),
                    choice.archived,
                )
                .on_click(cx.listener(move |shell, on: &bool, _, cx| {
                    shell.share_sheet.live_choice = Some(LiveChoice {
                        archived: *on,
                        ..choice
                    });
                    cx.notify();
                })),
            )
            .child(
                caption(live.not_sent, cx)
                    .id("share-sheet-live-not-sent")
                    .test_support()
                    .whitespace_normal(),
            )
            .when(!nothing, |part| {
                part.child(
                    h_flex().child(
                        design::text_button(
                            "share-sheet-live-more",
                            if self.live_details {
                                "Hide the list"
                            } else {
                                "See everything that will be sent"
                            },
                            cx,
                        )
                        .on_click(cx.listener(|shell, _, _, cx| {
                            shell.share_sheet.live_details = !shell.share_sheet.live_details;
                            cx.notify();
                        })),
                    ),
                )
            })
            .when(!nothing && self.live_details, |part| {
                part.child(Self::everything_sent(&live.preview, cx))
            })
            .into_any_element()
    }

    /// Words that appear with a choice, and are read out when they do.
    fn alert(id: &'static str, words: String, cx: &mut Context<Shell>) -> AnyElement {
        design::announced(
            div()
                .id(id)
                .test_support()
                .role(Role::Alert)
                .aria_label(words.clone())
                .w_full()
                .min_w_0()
                .sovra_text(TextRole::Detail, cx)
                .child(design::paragraph(words)),
        )
        .into_any_element()
    }

    fn note(id: &'static str, words: String, cx: &mut Context<Shell>) -> AnyElement {
        caption(words.clone(), cx)
            .id(id)
            .test_support()
            .role(Role::Note)
            .aria_label(words)
            .whitespace_normal()
            .into_any_element()
    }

    fn everything_sent(preview: &LivePreview, cx: &mut Context<Shell>) -> AnyElement {
        let t = design::tokens(cx);
        let about = preview.about.trim();
        let parts = [
            ("Name", preview.name.iter().cloned().collect()),
            (
                "Instructions",
                if about.is_empty() {
                    Vec::new()
                } else {
                    vec![about.to_owned()]
                },
            ),
            ("Tasks", preview.tasks.clone()),
            ("Archived tasks", preview.archived.clone()),
            ("Meetings with their notes", preview.meetings.clone()),
            ("Notes", preview.notes.clone()),
            ("Files", preview.files.clone()),
        ];
        v_flex()
            .id("share-sheet-live-details")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .children(
                parts
                    .into_iter()
                    .filter(|(_, lines)| !lines.is_empty())
                    .map(|(heading, lines)| {
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .gap(t.space.hair)
                            .child(caption(heading, cx))
                            .children(lines.into_iter().map(|line| {
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .sovra_text(TextRole::Detail, cx)
                                    .child(design::paragraph(line))
                            }))
                    }),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests;
