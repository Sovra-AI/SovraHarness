//! The Groups workspace: a modern two-pane master-detail view (persistent left Group
//! Rail + right group pane with 3 clean tabs: **Shared**, **People**, and **AI & Settings**).
//! Collapses to a compact top switcher pill on narrow windows (`< WidthClass::Large`).
//!
//! Plain words throughout; all domain rules live in `sovra_core::group`.

use std::collections::{BTreeMap, BTreeSet};

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _,
    button::ButtonVariants as _,
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::{
    AnyElement, AppContext as _, ClipboardItem, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, TestSupportExt as _, Window, div, prelude::FluentBuilder as _,
};
use sovra_core::group::{
    FeedFilter, GroupCommand, GroupEvent, GroupId, GroupPage, GroupTab, OpHash, PersonId,
    Reachability, Role, ShareRequestId, Space, role_name,
};
use sovra_core::models::ChromeKey;
use sovra_core::{Command, Timestamp};

use crate::RuntimeClient;
use crate::design::{self, SovraStyled as _, Surface, TextRole, WidthClass};
use crate::models_view::{ModelsView, caption};

mod ai_settings;
mod answer_details;
mod feed;
mod invite_modal;
mod onboarding;
mod people;
mod rail;

use invite_modal::InviteMode;

/// Onboarding path picked outside a group or inside the `+ Start or Join` modal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Setup {
    Choose,
    Personal,
    Start,
    JoinLink,
    JoinCode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Starting {
    Create,
    Join,
}

/// Which invite mode and recipient produced the most recent link or short code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct InviteTarget {
    pub(super) mode: InviteMode,
    pub(super) label: String,
}

/// Per-group unsent drafts kept in memory when switching groups.
struct GroupDrafts {
    note: String,
    with: Option<PersonId>,
    department: Option<OpHash>,
    pending_file_path: Option<String>,
    file_caption: Option<String>,
    question: String,
    invitee: String,
    role: Role,
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "independent UI modal/accordion/editing flags for the Groups workspace"
)]
pub(crate) struct GroupsForm {
    pub(super) width_class: WidthClass,
    draft_group: Option<GroupId>,
    drafts: BTreeMap<GroupId, GroupDrafts>,
    pub(super) group_name: Entity<InputState>,
    pub(super) your_name: Entity<InputState>,
    pub(super) computer_name: Entity<InputState>,
    pub(super) join_link: Entity<InputState>,
    pub(super) join_code: Entity<InputState>,
    pub(super) find_person: Entity<InputState>,
    pub(super) find_feed: Entity<InputState>,
    pub(super) invite_name: Entity<InputState>,
    pub(super) invite_role: Role,
    pub(super) invite_mode: InviteMode,
    pub(super) pending_invite_target: Option<InviteTarget>,
    pub(super) invite_target: Option<InviteTarget>,
    pub(super) pending_short_code_target: Option<InviteTarget>,
    pub(super) short_code_target: Option<InviteTarget>,
    pub(super) created_personal: bool,
    pub(super) rename_input: Entity<InputState>,
    pub(super) editing_name: bool,
    pub(super) share: Entity<InputState>,
    /// The note box has the keyboard, so its pill shows the focus edge.
    pub(super) share_focused: bool,
    /// The box that asks the group has the keyboard.
    pub(super) ask_focused: bool,
    pub(super) audience_search: Entity<InputState>,
    pub(super) audience_open: bool,
    pub(super) share_with: Option<PersonId>,
    pub(super) share_department: Option<OpHash>,
    pub(super) feed_filter: FeedFilter,
    pub(super) correcting: Option<OpHash>,
    pub(super) correction: Entity<InputState>,
    pub(super) correction_sent: Option<OpHash>,
    pub(super) relay: Entity<InputState>,
    pub(super) relay_sent: Option<String>,
    pub(super) ask: Entity<InputState>,
    pub(super) asking: Option<String>,
    pub(super) department_name: Entity<InputState>,
    pub(super) department_members: BTreeSet<PersonId>,
    pub(super) editing_circle: Option<OpHash>,
    pub(super) circle_open: bool,
    pub(super) circle_sent: Option<(
        sovra_core::swarm::department::DepartmentId,
        String,
        BTreeSet<PersonId>,
    )>,
    pub(super) circle_problem: Option<&'static str>,
    pub(super) role_dropdown_for: Option<PersonId>,
    pub(super) expanded_person: Option<PersonId>,
    pub(super) collapsed_solo_me: Option<PersonId>,
    pub(super) confirm_remove: Option<String>,
    pub(super) confirm_erase: Option<OpHash>,
    pub(super) confirm_leave: bool,
    pub(super) copy_pending: bool,
    pub(super) copied_link: Option<String>,
    pub(super) copied_code: Option<String>,
    pub(super) retrying: bool,
    pub(super) starting: Option<Starting>,
    pub(super) next_share_request: u64,
    pub(super) pending_share_request: Option<ShareRequestId>,
    pub(super) note_sending: Option<(String, BTreeSet<OpHash>)>,
    pub(super) note_last_submitted: Option<String>,
    pub(super) note_status: Option<String>,
    pub(super) feed_shown: usize,
    pub(super) share_toast: Option<String>,
    pub(super) imported_ops: BTreeSet<OpHash>,
    /// What was added from here, and the last change the copy has.
    pub(super) joined_projects: BTreeMap<(GroupId, Space, String), OpHash>,
    pub(super) pending_file_path: Option<String>,
    pub(super) file_caption: Option<String>,
    pub(super) start_or_join_modal: bool,
    pub(super) invite_modal: bool,
    pub(super) modal_focus: gpui_kit::FocusHandle,
    pub(super) advanced_open: bool,
    /// **What may Family ask about?** is open instead of the tab.
    pub(super) answers_open: bool,
    pub(super) answers_search: Entity<InputState>,
    /// A list was asked for and has not arrived.
    pub(super) answers_waiting: bool,
    /// Put the cursor in the search box of a list that has just opened.
    pub(super) answers_focus: bool,
    pub(super) clear: Vec<(Entity<InputState>, String)>,
    pub(crate) setup: Setup,
    pub(crate) tab: Option<GroupTab>,
    _subscriptions: Vec<Subscription>,
}

pub(super) fn default_user_name() -> String {
    "Me".to_owned()
}

pub(super) fn default_computer_name() -> String {
    "This computer".to_owned()
}

pub(super) fn default_computer_hint() -> &'static str {
    "For example: Linux Desktop or MacBook"
}

pub(super) fn is_six_digits(code: &str) -> bool {
    let digits = code
        .chars()
        .filter(|ch| !ch.is_whitespace() && *ch != '-')
        .count();
    digits == 6
        && code
            .chars()
            .all(|ch| ch.is_ascii_digit() || ch.is_whitespace() || ch == '-')
}

pub(super) fn invite_target_for_person(name: &str, role: Role) -> InviteTarget {
    let trimmed = name.trim();
    let label = if trimmed.is_empty() {
        format!("Link for new {}", role_name(role))
    } else {
        format!("Link for {trimmed} ({})", role_name(role))
    };
    InviteTarget {
        mode: InviteMode::LinkAndQr,
        label,
    }
}

pub(super) fn invite_target_for_own_device() -> InviteTarget {
    InviteTarget {
        mode: InviteMode::OwnDevice,
        label: "Link for your other computer".to_owned(),
    }
}

pub(super) fn short_code_target_for_person(name: &str, role: Role) -> InviteTarget {
    let trimmed = name.trim();
    let label = if trimmed.is_empty() {
        format!("Code for new {}", role_name(role))
    } else {
        format!("Code for {trimmed} ({})", role_name(role))
    };
    InviteTarget {
        mode: InviteMode::ShortCode,
        label,
    }
}

pub(super) fn short_code_target_for_own_device() -> InviteTarget {
    InviteTarget {
        mode: InviteMode::OwnDevice,
        label: "Code for your other computer".to_owned(),
    }
}

impl GroupsForm {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<ModelsView>) -> Self {
        let input =
            |placeholder: &'static str, window: &mut Window, cx: &mut Context<ModelsView>| {
                cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
            };
        let prefill = |value: String,
                       placeholder: &'static str,
                       window: &mut Window,
                       cx: &mut Context<ModelsView>| {
            cx.new(|cx| {
                let mut state = InputState::new(window, cx).placeholder(placeholder);
                state.set_value(value, window, cx);
                state
            })
        };
        let group_name = input("For example: Family or Design Team", window, cx);
        let your_name = prefill(default_user_name(), "Your name", window, cx);
        let computer_name = prefill(default_computer_name(), "This computer", window, cx);
        let join_link = input("Paste the link that starts with sovra://join", window, cx);
        let join_code = input("For example: 123 456", window, cx);
        let find_person = input("Find a person…", window, cx);
        let find_feed = input("Search notes, files, projects, helpers…", window, cx);
        let invite_name = input("Their name", window, cx);
        let rename_input = input("Group name", window, cx);
        let share = input("Write a note for your group…", window, cx);
        let audience_search = input("Filter people or circles…", window, cx);
        let correction = input("Updated wording…", window, cx);
        let relay = input("https://relay.example.com", window, cx);
        let ask = input("Ask your group's memories…", window, cx);
        let department_name = input("Circle name (for example: Legal)", window, cx);
        let answers_search = input("Search your saved details…", window, cx);

        let sub =
            |entity: &Entity<InputState>, window: &mut Window, cx: &mut Context<ModelsView>| {
                cx.subscribe_in(entity, window, |_, _, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                })
            };
        let subscriptions =
            vec![
                cx.subscribe_in(&group_name, window, |view, _, event: &InputEvent, _, cx| {
                    match event {
                        InputEvent::Change => cx.notify(),
                        InputEvent::PressEnter { .. } => view.submit_create_group(cx),
                        _ => {}
                    }
                }),
                sub(&your_name, window, cx),
                cx.subscribe_in(
                    &computer_name,
                    window,
                    |view, _, event: &InputEvent, _, cx| match event {
                        InputEvent::Change => cx.notify(),
                        InputEvent::PressEnter { .. }
                            if view.groups_form.setup == Setup::Personal =>
                        {
                            view.submit_create_personal_group(cx);
                        }
                        _ => {}
                    },
                ),
                cx.subscribe_in(
                    &join_link,
                    window,
                    |view, _, event: &InputEvent, _, cx| match event {
                        InputEvent::Change => cx.notify(),
                        InputEvent::PressEnter { .. } => view.submit_join_by_link(cx),
                        _ => {}
                    },
                ),
                cx.subscribe_in(
                    &join_code,
                    window,
                    |view, _, event: &InputEvent, _, cx| match event {
                        InputEvent::Change => cx.notify(),
                        InputEvent::PressEnter { .. } => view.submit_join_by_code(cx),
                        _ => {}
                    },
                ),
                sub(&find_person, window, cx),
                sub(&find_feed, window, cx),
                cx.subscribe_in(
                    &invite_name,
                    window,
                    |view, _, event: &InputEvent, _, cx| match event {
                        InputEvent::Change => cx.notify(),
                        InputEvent::PressEnter { .. } => view.submit_invite_current_mode(cx),
                        _ => {}
                    },
                ),
                cx.subscribe_in(
                    &share,
                    window,
                    |view, _, event: &InputEvent, _, cx| match event {
                        InputEvent::Change => cx.notify(),
                        InputEvent::Focus | InputEvent::Blur => {
                            view.groups_form.share_focused = matches!(event, InputEvent::Focus);
                            cx.notify();
                        }
                        InputEvent::PressEnter { .. } => {}
                    },
                ),
                sub(&audience_search, window, cx),
                cx.subscribe_in(&correction, window, |view, _, event: &InputEvent, _, cx| {
                    match event {
                        InputEvent::Change => cx.notify(),
                        InputEvent::PressEnter { .. } => view.submit_correction(cx),
                        _ => {}
                    }
                }),
                cx.subscribe_in(
                    &relay,
                    window,
                    |view, _, event: &InputEvent, _, cx| match event {
                        InputEvent::Change => cx.notify(),
                        InputEvent::PressEnter { .. } => view.submit_relay(cx),
                        _ => {}
                    },
                ),
                cx.subscribe_in(
                    &ask,
                    window,
                    |view, _, event: &InputEvent, _, cx| match event {
                        InputEvent::Change => cx.notify(),
                        InputEvent::PressEnter { .. } => view.submit_ask_group(cx),
                        InputEvent::Focus | InputEvent::Blur => {
                            view.groups_form.ask_focused = matches!(event, InputEvent::Focus);
                            cx.notify();
                        }
                    },
                ),
                sub(&department_name, window, cx),
                cx.subscribe_in(
                    &answers_search,
                    window,
                    |view, _, event: &InputEvent, _, cx| {
                        if matches!(event, InputEvent::Change) {
                            view.list_answer_details(None, cx);
                        }
                    },
                ),
                cx.subscribe_in(
                    &rename_input,
                    window,
                    |view, _, event: &InputEvent, _, cx| match event {
                        InputEvent::Change => cx.notify(),
                        InputEvent::PressEnter { .. } => view.submit_rename_group(cx),
                        _ => {}
                    },
                ),
            ];

        Self {
            width_class: WidthClass::Expanded,
            draft_group: None,
            drafts: BTreeMap::new(),
            group_name,
            your_name,
            computer_name,
            join_link,
            join_code,
            find_person,
            find_feed,
            invite_name,
            invite_role: Role::Member,
            invite_mode: InviteMode::LinkAndQr,
            pending_invite_target: None,
            invite_target: None,
            pending_short_code_target: None,
            short_code_target: None,
            created_personal: false,
            rename_input,
            editing_name: false,
            share,
            share_focused: false,
            ask_focused: false,
            audience_search,
            audience_open: false,
            share_with: None,
            share_department: None,
            feed_filter: FeedFilter::All,
            correcting: None,
            correction,
            correction_sent: None,
            relay,
            relay_sent: None,
            ask,
            asking: None,
            department_name,
            department_members: BTreeSet::new(),
            editing_circle: None,
            circle_open: false,
            circle_sent: None,
            circle_problem: None,
            role_dropdown_for: None,
            expanded_person: None,
            collapsed_solo_me: None,
            confirm_remove: None,
            confirm_erase: None,
            confirm_leave: false,
            copy_pending: false,
            copied_link: None,
            copied_code: None,
            retrying: false,
            starting: None,
            next_share_request: 1,
            pending_share_request: None,
            note_sending: None,
            note_last_submitted: None,
            note_status: None,
            feed_shown: 20,
            share_toast: None,
            imported_ops: BTreeSet::new(),
            joined_projects: BTreeMap::new(),
            pending_file_path: None,
            file_caption: None,
            start_or_join_modal: false,
            invite_modal: false,
            modal_focus: cx.focus_handle(),
            advanced_open: false,
            answers_open: false,
            answers_search,
            answers_waiting: false,
            answers_focus: false,
            clear: Vec::new(),
            setup: Setup::Choose,
            tab: None,
            _subscriptions: subscriptions,
        }
    }

    pub(super) fn alloc_request_id(&mut self) -> ShareRequestId {
        let id = ShareRequestId(self.next_share_request);
        self.next_share_request = self.next_share_request.wrapping_add(1).max(1);
        id
    }

    fn reset_for_another_group(&mut self) {
        self.confirm_leave = false;
        self.confirm_erase = None;
        self.confirm_remove = None;
        self.editing_name = false;
        self.editing_circle = None;
        self.circle_open = false;
        self.department_members.clear();
        self.role_dropdown_for = None;
        self.expanded_person = None;
        self.collapsed_solo_me = None;
        self.audience_open = false;
        self.correcting = None;
        self.correction_sent = None;
        self.pending_share_request = None;
        self.note_sending = None;
        self.note_last_submitted = None;
        self.note_status = None;
        self.feed_shown = 20;
        self.tab = None;
        self.share_toast = None;
        self.asking = None;
        self.circle_sent = None;
        self.circle_problem = None;
        self.invite_target = None;
        self.pending_invite_target = None;
        self.short_code_target = None;
        self.pending_short_code_target = None;
        self.copied_code = None;
        self.feed_filter = FeedFilter::All;
        self.answers_open = false;
        self.answers_waiting = false;
        self.answers_focus = false;
    }
}

impl ModelsView {
    pub(crate) fn apply_group_event(&mut self, event: GroupEvent, cx: &mut Context<Self>) {
        self.reset_when_group_changes(&event);
        match &event {
            GroupEvent::Shared {
                group_name,
                request_id,
                ..
            } => {
                if request_id.is_some() && *request_id == self.groups_form.pending_share_request {
                    let text = value(&self.groups_form.share, cx);
                    self.groups_form.pending_share_request = None;
                    self.groups_form.pending_file_path = None;
                    self.groups_form.file_caption = None;
                    self.groups_form.share_toast = Some(format!("Shared with {group_name}."));
                    if !text.is_empty() {
                        self.groups_form
                            .clear
                            .push((self.groups_form.share.clone(), text));
                    }
                    self.groups.problem = None;
                }
            }
            GroupEvent::ShareFailed {
                request_id,
                problem,
                ..
            } => {
                if self.groups_form.pending_share_request == Some(*request_id) {
                    self.groups_form.pending_share_request = None;
                    self.groups_form.share_toast = None;
                    self.groups.problem = Some(problem.clone());
                }
            }
            GroupEvent::Knowledge(details) => {
                let me = self.groups.this_computer;
                if let Some(old) = self.groups_form.correction_sent
                    && details
                        .iter()
                        .any(|d| Some(d.author) == me && d.replaces.contains(&old))
                {
                    self.groups_form.correction_sent = None;
                    if self.groups_form.correcting == Some(old) {
                        self.groups_form.correcting = None;
                    }
                }
                let matched_sending =
                    self.groups_form
                        .note_sending
                        .as_ref()
                        .and_then(|(submitted, existing)| {
                            details
                                .iter()
                                .any(|d| {
                                    Some(d.author) == me
                                        && !existing.contains(&d.id)
                                        && d.text.trim() == submitted.trim()
                                })
                                .then(|| submitted.clone())
                        });
                let matched_after_problem = matched_sending
                    .is_none()
                    .then(|| {
                        self.groups_form
                            .note_last_submitted
                            .as_ref()
                            .and_then(|submitted| {
                                details
                                    .iter()
                                    .any(|d| {
                                        Some(d.author) == me && d.text.trim() == submitted.trim()
                                    })
                                    .then(|| submitted.clone())
                            })
                    })
                    .flatten();
                if let Some(submitted) = matched_sending.or(matched_after_problem) {
                    self.groups_form.note_sending = None;
                    self.groups_form.note_last_submitted = None;
                    self.groups_form.note_status = None;
                    self.groups_form.share_toast = Some("Note shared.".into());
                    self.groups_form
                        .clear
                        .push((self.groups_form.share.clone(), submitted));
                    self.groups.problem = None;
                }
            }
            GroupEvent::Unavailable(_) => {
                self.groups_form.retrying = false;
                self.groups_form.starting = None;
            }
            GroupEvent::Loaded { group, .. } => {
                self.groups_form.retrying = false;
                if self.groups_form.starting == Some(Starting::Create) && group.is_some() {
                    self.groups_form.start_or_join_modal = false;
                    self.groups_form.invite_mode =
                        if std::mem::take(&mut self.groups_form.created_personal) {
                            InviteMode::OwnDevice
                        } else {
                            InviteMode::LinkAndQr
                        };
                    self.groups_form.invite_modal = true;
                }
                self.groups_form.starting = None;
            }
            GroupEvent::Memberships(_) => {
                // Runtime sends Memberships right before Changed during Create; preserve
                // Starting::Create so Changed can auto-open the Invite modal afterwards.
                if self.groups_form.starting != Some(Starting::Create) {
                    self.groups_form.starting = None;
                }
            }
            GroupEvent::Changed(group) => {
                if self.groups_form.starting == Some(Starting::Create) {
                    self.groups_form.starting = None;
                    self.groups_form.start_or_join_modal = false;
                    self.groups_form.invite_mode =
                        if std::mem::take(&mut self.groups_form.created_personal) {
                            InviteMode::OwnDevice
                        } else {
                            InviteMode::LinkAndQr
                        };
                    self.groups_form.invite_modal = true;
                }
                if let Some((slug, name, members)) = self.groups_form.circle_sent.take()
                    && group
                        .departments
                        .values()
                        .any(|circle| circle.slug == slug && circle.members == members)
                {
                    self.groups_form
                        .clear
                        .push((self.groups_form.department_name.clone(), name));
                    self.groups_form.circle_open = false;
                    self.groups_form.editing_circle = None;
                }
            }
            GroupEvent::Pairing(step) => {
                if matches!(
                    step,
                    sovra_core::group::PairingStep::Admitted { .. }
                        | sovra_core::group::PairingStep::Failed(_)
                        | sovra_core::group::PairingStep::Cancel
                ) && self.groups_form.starting == Some(Starting::Join)
                {
                    self.groups_form.starting = None;
                }
                if matches!(step, sovra_core::group::PairingStep::Admitted { .. }) {
                    self.groups_form.start_or_join_modal = false;
                }
            }
            GroupEvent::Relay(relay) => {
                if let Some(sent) = self.groups_form.relay_sent.take()
                    && Some(&sent) == relay.as_ref()
                {
                    self.groups_form
                        .clear
                        .push((self.groups_form.relay.clone(), sent));
                }
            }
            GroupEvent::Answers { question, .. } => {
                if let Some(asked) = self.groups_form.asking.take()
                    && &asked == question
                {
                    self.groups_form
                        .clear
                        .push((self.groups_form.ask.clone(), asked));
                }
            }
            GroupEvent::AnswerChoices(found) => {
                // Typed further since: the list for those words is on its way.
                if found.search != value(&self.groups_form.answers_search, cx) {
                    return;
                }
                self.groups_form.answers_waiting = false;
            }
            GroupEvent::InviteReady { link, .. } => {
                self.groups_form.invite_target = self.groups_form.pending_invite_target.take();
                if self.groups_form.copy_pending {
                    cx.write_to_clipboard(ClipboardItem::new_string(link.clone()));
                    self.groups_form.copied_link = Some(link.clone());
                }
                self.groups_form.copy_pending = false;
                self.groups_form.invite_modal = true;
            }
            GroupEvent::ShortCodeReady { .. } => {
                self.groups_form.short_code_target =
                    self.groups_form.pending_short_code_target.take();
                self.groups_form.copied_code = None;
                self.groups_form.invite_modal = true;
            }
            GroupEvent::Problem(_) => {
                self.groups_form.starting = None;
                self.groups_form.created_personal = false;
                self.groups_form.asking = None;
                self.groups_form.circle_sent = None;
                self.groups_form.relay_sent = None;
                self.groups_form.copy_pending = false;
                self.groups_form.pending_invite_target = None;
                self.groups_form.pending_short_code_target = None;
                self.groups_form.pending_share_request = None;
                if let Some((submitted, _)) = self.groups_form.note_sending.take() {
                    self.groups_form.note_last_submitted = Some(submitted);
                    self.groups_form.note_status = None;
                }
            }
            GroupEvent::LeftGroup => {
                self.groups_form.answers_open = false;
                self.groups_form.setup = Setup::Choose;
                self.groups_form.tab = None;
                self.groups_form.confirm_leave = false;
                self.groups_form.invite_modal = false;
                self.groups_form.start_or_join_modal = false;
                self.groups_form.pending_share_request = None;
                self.groups_form.share_toast = None;
            }
            _ => {}
        }
        self.groups.apply(event);
        cx.notify();
    }

    fn reset_when_group_changes(&mut self, event: &GroupEvent) {
        let loaded = self.groups.group.as_ref().map(|g| g.group);
        let shown = |list: &[sovra_core::group::GroupSummary]| {
            list.iter().find(|g| g.shown).map(|g| g.group)
        };
        let before = shown(&self.groups.memberships).or(loaded);
        let after = match event {
            GroupEvent::Memberships(list) => shown(list),
            GroupEvent::Changed(group)
            | GroupEvent::Loaded {
                group: Some(group), ..
            } => Some(group.group),
            _ => return,
        };
        if before.is_some() && after != before {
            self.groups_form.reset_for_another_group();
        }
    }

    pub(crate) fn settle_group_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let form = &mut self.groups_form;
        for (input, kept) in std::mem::take(&mut form.clear) {
            if input.read(cx).value().trim() != kept.trim() {
                continue;
            }
            input.update(cx, |input, cx| input.set_value("", window, cx));
            if input == form.department_name {
                form.department_members.clear();
            }
        }
        if std::mem::take(&mut form.answers_focus) {
            form.answers_search
                .update(cx, |input, cx| input.focus(window, cx));
        }
        let current = self.groups.group.as_ref().map(|g| g.group);
        if current == form.draft_group {
            return;
        }
        if let Some(previous) = form.draft_group {
            form.drafts.insert(
                previous,
                GroupDrafts {
                    note: form.share.read(cx).value().to_string(),
                    with: form.share_with.take(),
                    department: form.share_department.take(),
                    pending_file_path: form.pending_file_path.take(),
                    file_caption: form.file_caption.take(),
                    question: form.ask.read(cx).value().to_string(),
                    invitee: form.invite_name.read(cx).value().to_string(),
                    role: form.invite_role,
                },
            );
        }
        form.draft_group = current;
        let saved = current.and_then(|id| form.drafts.remove(&id));
        form.share_with = saved.as_ref().and_then(|d| d.with);
        form.share_department = saved.as_ref().and_then(|d| d.department);
        form.pending_file_path = saved.as_ref().and_then(|d| d.pending_file_path.clone());
        form.file_caption = saved.as_ref().and_then(|d| d.file_caption.clone());
        form.invite_role = saved.as_ref().map_or(Role::Member, |d| d.role);
        for (input, text) in [
            (&form.share, saved.as_ref().map(|d| d.note.as_str())),
            (&form.ask, saved.as_ref().map(|d| d.question.as_str())),
            (
                &form.invite_name,
                saved.as_ref().map(|d| d.invitee.as_str()),
            ),
        ] {
            input.update(cx, |input, cx| {
                input.set_value(text.unwrap_or_default().to_owned(), window, cx);
            });
        }
        form.drafts
            .retain(|id, _| self.groups.memberships.iter().any(|g| g.group == *id));
    }

    pub(crate) fn open_group_page(&mut self, page: GroupPage, cx: &mut Context<Self>) {
        self.groups_form.tab = Some(page.tab());
        match page {
            GroupPage::Invite => self.groups_form.invite_modal = true,
            GroupPage::History => self.groups_form.advanced_open = true,
            GroupPage::Departments => self.groups_form.circle_open = true,
            GroupPage::Answers if self.groups.group.is_some() => {
                self.open_answer_details(cx);
                return;
            }
            _ => {}
        }
        self.groups_form.answers_open = false;
        cx.notify();
    }

    pub(super) fn create_and_copy_invite(
        &mut self,
        command: GroupCommand,
        target: InviteTarget,
        cx: &mut Context<Self>,
    ) {
        self.groups_form.pending_invite_target = Some(target);
        self.groups_form.copy_pending = self.sent_to_shown(command, cx);
        if !self.groups_form.copy_pending {
            self.groups_form.pending_invite_target = None;
        }
        self.groups_form.copied_link = None;
        cx.notify();
    }

    pub(super) fn request_short_code(
        &mut self,
        command: GroupCommand,
        target: InviteTarget,
        cx: &mut Context<Self>,
    ) {
        self.groups_form.pending_short_code_target = Some(target);
        if !self.sent_to_shown(command, cx) {
            self.groups_form.pending_short_code_target = None;
        }
        self.groups_form.copied_code = None;
        cx.notify();
    }

    pub(super) fn open_invite_modal(&mut self, mode: InviteMode, cx: &mut Context<Self>) {
        self.groups_form.invite_mode = mode;
        self.groups_form.invite_modal = true;
        cx.notify();
    }

    pub(super) fn submit_create_group(&mut self, cx: &mut Context<Self>) {
        if self.groups_form.starting.is_some() {
            return;
        }
        let form = &self.groups_form;
        let name = value(&form.group_name, cx);
        if name.is_empty() {
            return;
        }
        let your_name = value(&form.your_name, cx);
        let computer_name = value(&form.computer_name, cx);
        let command = GroupCommand::Create {
            name,
            your_name: if your_name.is_empty() {
                default_user_name()
            } else {
                your_name
            },
            computer_name: if computer_name.is_empty() {
                default_computer_name()
            } else {
                computer_name
            },
        };
        let ok = sent(command, cx);
        self.groups_form.created_personal = false;
        self.groups_form.starting = ok.then_some(Starting::Create);
        cx.notify();
    }

    pub(super) fn submit_create_personal_group(&mut self, cx: &mut Context<Self>) {
        if self.groups_form.starting.is_some() {
            return;
        }
        let computer_name = value(&self.groups_form.computer_name, cx);
        let command = GroupCommand::Create {
            name: "Personal".to_owned(),
            your_name: default_user_name(),
            computer_name: if computer_name.is_empty() {
                default_computer_name()
            } else {
                computer_name
            },
        };
        let ok = sent(command, cx);
        self.groups_form.created_personal = ok;
        self.groups_form.starting = ok.then_some(Starting::Create);
        cx.notify();
    }

    pub(super) fn submit_join_by_link(&mut self, cx: &mut Context<Self>) {
        if self.groups_form.starting.is_some() || self.groups.join_waiting.is_some() {
            return;
        }
        let link = value(&self.groups_form.join_link, cx);
        if link.is_empty() {
            return;
        }
        if matches!(
            sovra_core::group::InvitePreview::of(&link, Timestamp(now_millis())),
            Some(Err(_))
        ) {
            return;
        }
        let computer_name = value(&self.groups_form.computer_name, cx);
        let command = GroupCommand::Join {
            link,
            computer_name: if computer_name.is_empty() {
                default_computer_name()
            } else {
                computer_name
            },
        };
        self.groups_form.starting = sent(command, cx).then_some(Starting::Join);
        cx.notify();
    }

    pub(super) fn submit_join_by_code(&mut self, cx: &mut Context<Self>) {
        if self.groups_form.starting.is_some() || self.groups.join_waiting.is_some() {
            return;
        }
        let code = value(&self.groups_form.join_code, cx);
        if !is_six_digits(&code) {
            return;
        }
        let computer_name = value(&self.groups_form.computer_name, cx);
        let command = GroupCommand::JoinWithCode {
            code,
            computer_name: if computer_name.is_empty() {
                default_computer_name()
            } else {
                computer_name
            },
        };
        self.groups_form.starting = sent(command, cx).then_some(Starting::Join);
        cx.notify();
    }

    pub(super) fn submit_invite_current_mode(&mut self, cx: &mut Context<Self>) {
        if !self.groups.can_manage() {
            return;
        }
        let name = value(&self.groups_form.invite_name, cx);
        let role = self.groups_form.invite_role;
        match self.groups_form.invite_mode {
            InviteMode::LinkAndQr => {
                if !self.groups_form.copy_pending {
                    let target = invite_target_for_person(&name, role);
                    self.create_and_copy_invite(
                        GroupCommand::InvitePerson { name, role },
                        target,
                        cx,
                    );
                }
            }
            InviteMode::ShortCode => {
                let target = short_code_target_for_person(&name, role);
                self.request_short_code(
                    GroupCommand::ShowShortCode {
                        kind: sovra_core::group::InviteKind::Person { name, role },
                    },
                    target,
                    cx,
                );
            }
            InviteMode::OwnDevice => {}
        }
    }

    pub(super) fn submit_rename_group(&mut self, cx: &mut Context<Self>) {
        let next = value(&self.groups_form.rename_input, cx);
        if !next.is_empty() {
            self.sent_to_shown(GroupCommand::Rename { name: next }, cx);
        }
        self.groups_form.editing_name = false;
        cx.notify();
    }

    pub(super) fn submit_correction(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.groups_form.correcting else {
            return;
        };
        let text = value(&self.groups_form.correction, cx);
        if !text.is_empty() {
            let correct = GroupCommand::Correct {
                details: vec![id],
                text,
            };
            self.groups_form.correction_sent = self.sent_to_shown(correct, cx).then_some(id);
        }
        cx.notify();
    }

    pub(super) fn submit_ask_group(&mut self, cx: &mut Context<Self>) {
        let question = value(&self.groups_form.ask, cx);
        if question.is_empty() || self.groups_form.asking.is_some() {
            return;
        }
        let cmd = GroupCommand::AskGroup {
            question: question.clone(),
        };
        self.groups_form.asking = self.sent_to_shown(cmd, cx).then_some(question);
        cx.notify();
    }

    pub(super) fn submit_relay(&mut self, cx: &mut Context<Self>) {
        if self.groups_form.relay_sent.is_some() {
            return;
        }
        let relay = value(&self.groups_form.relay, cx);
        let current = self.groups.relay.as_ref();
        if matches!(sovra_core::group::check_relay(&relay), Ok(Some(ref r)) if Some(r) != current) {
            self.groups_form.relay_sent = sent(
                GroupCommand::SetRelay {
                    relay: relay.clone(),
                },
                cx,
            )
            .then_some(relay);
        }
        cx.notify();
    }

    pub(super) fn active_tab(&self) -> GroupTab {
        self.groups_form
            .tab
            .unwrap_or_else(|| self.groups.starting_page().tab())
    }

    /// Who gets what is shared from this page. `None` when one person is chosen and Sovra
    /// cannot tell who you are in the group, so that it never becomes everyone.
    pub(super) fn current_space(&self) -> Option<Space> {
        match (
            self.groups_form.share_department,
            self.groups_form.share_with,
        ) {
            (Some(id), _) => Some(Space::Department { id }),
            (None, Some(person)) => (self.groups.my_person()).map(|me| Space::pair(me, person)),
            (None, None) => Some(Space::Group),
        }
    }

    pub(crate) fn render_groups_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let wide = self.groups_form.width_class >= WidthClass::Large;
        let has_group = self.groups.group.is_some();

        let body = if !self.groups.loaded {
            if let Some(problem) = self.groups.unavailable.clone() {
                v_flex()
                    .id("groups-column")
                    .test_support()
                    .w_full()
                    .max_w(t.layout.reading_width)
                    .mx_auto()
                    .child(self.render_unavailable(problem.message().to_owned(), cx))
                    .into_any_element()
            } else {
                v_flex()
                    .id("groups-loading")
                    .test_support()
                    .w_full()
                    .gap(t.space.small)
                    .child(words("Getting your groups ready…", cx))
                    .into_any_element()
            }
        } else if !has_group {
            v_flex()
                .id("groups-column")
                .test_support()
                .w_full()
                .max_w(t.layout.reading_width)
                .mx_auto()
                .gap(t.space.medium)
                .child(
                    design::page_header(
                        design::chrome(cx, ChromeKey::NavGroups),
                        "Private sharing with people you trust.",
                        cx,
                    )
                    .id("groups-page-title")
                    .test_support(),
                )
                .children(self.render_problem_banner(cx))
                .child(self.render_onboarding(false, cx))
                .into_any_element()
        } else {
            self.render_group_workspace(wide, cx)
        };

        let main_pane = v_flex()
            .id("groups-scroll")
            .role(gpui_kit::Role::ScrollView)
            .aria_label("Groups")
            .test_support()
            .flex_1()
            .min_w_0()
            .h_full()
            .min_h_0()
            .p(t.space.large)
            .overflow_y_scroll()
            .child(body);

        let mut root = div()
            .id("sovra-groups-view")
            .test_support()
            .relative()
            .size_full()
            .min_w_0()
            .min_h_0()
            .on_key_down(cx.listener(|view, event: &gpui_kit::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() {
                    if view.groups_form.invite_modal {
                        view.groups_form.invite_modal = false;
                        cx.stop_propagation();
                        cx.notify();
                    } else if view.groups_form.start_or_join_modal {
                        view.groups_form.start_or_join_modal = false;
                        view.groups_form.starting = None;
                        cx.stop_propagation();
                        cx.notify();
                    } else if view.groups_form.answers_open {
                        view.close_answer_details(cx);
                        cx.stop_propagation();
                    }
                }
            }))
            .child(design::width_probe(cx, |view: &mut Self| {
                &mut view.groups_form.width_class
            }));

        if has_group && wide {
            root = root.child(
                h_flex()
                    .size_full()
                    .min_w_0()
                    .min_h_0()
                    .child(self.render_group_rail(cx))
                    .child(main_pane),
            );
        } else {
            root = root.child(main_pane);
        }

        if self.groups_form.start_or_join_modal {
            root = root.child(self.render_start_or_join_modal(cx));
        }
        if self.groups_form.invite_modal && has_group {
            root = root.child(self.render_invite_modal(cx));
        }

        root.into_any_element()
    }

    fn render_unavailable(&self, message: String, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let retrying = self.groups_form.retrying;
        v_flex()
            .id("groups-unavailable")
            .test_support()
            .w_full()
            .max_w(t.layout.reading_width)
            .mx_auto()
            .gap(t.space.small)
            .p(t.space.large)
            .sovra_surface(Surface::Matte, cx)
            .child(heading("Groups couldn't start", cx))
            .child(
                words(message.clone(), cx)
                    .id("groups-unavailable-why")
                    .aria_label(message)
                    .test_support(),
            )
            .child(
                design::primary_button(
                    "groups-retry",
                    if retrying { "Trying…" } else { "Try again" },
                    cx,
                )
                .disabled(retrying)
                .on_click(cx.listener(|view, _, _, cx| {
                    view.groups_form.retrying = sent(GroupCommand::Load, cx);
                    cx.notify();
                })),
            )
            .into_any_element()
    }

    fn render_problem_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let problem = self.groups.problem.as_ref()?;
        let t = design::tokens(cx);
        Some(
            div()
                .id("groups-problem")
                .role(gpui_kit::Role::Status)
                .aria_label(problem.message().to_owned())
                .test_support()
                .w_full()
                .whitespace_normal()
                .p(t.space.compact)
                .sovra_surface(Surface::Subtle, cx)
                .border_1()
                .border_color(cx.theme().danger)
                .sovra_text(TextRole::Body, cx)
                .text_color(cx.theme().danger)
                .child(problem.message().to_owned())
                .into_any_element(),
        )
    }

    fn render_group_workspace(&self, wide: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let active_tab = self.active_tab();
        let tab_content = match active_tab {
            GroupTab::Shared => self.render_shared_tab(cx),
            GroupTab::People => self.render_people_tab(cx),
            GroupTab::AiSettings if self.groups_form.answers_open => self.render_answer_details(cx),
            GroupTab::AiSettings => self.render_ai_settings_tab(cx),
        };
        let unread = self
            .groups
            .memberships
            .iter()
            .find(|m| m.shown)
            .map_or(0, |m| m.new);

        let modal_open = self.groups_form.start_or_join_modal || self.groups_form.invite_modal;
        let top_picture_check = (!modal_open)
            .then(|| self.render_picture_check(cx))
            .flatten();
        let top_problem_banner = (!modal_open)
            .then(|| self.render_problem_banner(cx))
            .flatten();

        v_flex()
            .id("groups-column")
            .test_support()
            .w_full()
            .max_w(t.layout.reading_width)
            .min_w_0()
            .mx_auto()
            .flex_shrink_0()
            .gap(t.space.medium)
            .when(!wide, |col| col.child(self.render_compact_switcher(cx)))
            .children(top_picture_check)
            .children(top_problem_banner)
            .children(self.render_answer_notice(cx))
            .children(self.groups.notice.as_ref().map(|notice| {
                h_flex()
                    .id("groups-notice")
                    .role(gpui_kit::Role::Status)
                    .aria_label(notice.clone())
                    .test_support()
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(t.space.small)
                    .p(t.space.compact)
                    .sovra_surface(Surface::Subtle, cx)
                    .border_1()
                    .border_color(cx.theme().primary)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .sovra_text(TextRole::Body, cx)
                            .child(notice.clone()),
                    )
                    .child(
                        design::button("groups-notice-dismiss", "Dismiss", cx)
                            .ghost()
                            .xsmall()
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.groups.notice = None;
                                cx.notify();
                            })),
                    )
            }))
            .children(self.groups_form.share_toast.as_ref().map(|toast| {
                h_flex()
                    .id("groups-share-toast")
                    .role(gpui_kit::Role::Status)
                    .aria_label(toast.clone())
                    .test_support()
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(t.space.small)
                    .p(t.space.compact)
                    .sovra_surface(Surface::Subtle, cx)
                    .border_1()
                    .border_color(cx.theme().success)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(cx.theme().success)
                            .child(format!("✓ {toast}")),
                    )
                    .child(
                        design::button("groups-share-toast-dismiss", "Dismiss", cx)
                            .ghost()
                            .xsmall()
                            .accessibility_label("Dismiss notification")
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.groups_form.share_toast = None;
                                cx.notify();
                            })),
                    )
            }))
            .child(self.render_workspace_header(cx))
            .child(
                h_flex()
                    .id("groups-tabs")
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.compact)
                    .pb(t.space.compact)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .children(GroupTab::ALL.into_iter().map(|tab| {
                        let people_count = self.groups.group.as_ref().map_or(0, |g| g.people.len());
                        let (label, spoken) = match (tab, unread) {
                            (GroupTab::Shared, n) if n > 0 => {
                                (format!("Shared ({n})"), format!("Shared, {n} new"))
                            }
                            (GroupTab::People, _) if people_count > 0 => (
                                format!("People ({people_count})"),
                                format!("People, {people_count}"),
                            ),
                            _ => (tab.title().to_owned(), tab.title().to_owned()),
                        };
                        design::button(("groups-tab", tab as usize), label, cx)
                            .small()
                            .selected(active_tab == tab)
                            .toggled(active_tab == tab)
                            .accessibility_label(spoken)
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.groups_form.tab = Some(tab);
                                view.groups_form.answers_open = false;
                                view.groups_form.role_dropdown_for = None;
                                view.groups_form.audience_open = false;
                                view.groups_form.share_toast = None;
                                cx.notify();
                            }))
                    })),
            )
            .child(tab_content)
            .into_any_element()
    }

    fn render_workspace_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let Some(group) = self.groups.group.as_ref() else {
            return div().id("groups-header").into_any_element();
        };
        let can_manage = self.groups.can_manage();
        let now = Timestamp(now_millis());
        let reach = self.groups.network.reach;
        let dot_color = match reach {
            Reachability::Anywhere => cx.theme().success,
            Reachability::Connecting => t.text_secondary,
            Reachability::SameNetworkOnly => cx.theme().warning,
            Reachability::Offline => cx.theme().danger,
        };
        let online_summary = self.groups.connection_summary(now);
        let role_label = self.groups.my_role().map_or("Member", role_name);

        let title_area: AnyElement = if self.groups_form.editing_name {
            h_flex()
                .flex_1()
                .min_w_0()
                .flex_wrap()
                .gap(t.space.compact)
                .items_center()
                .child(
                    div().flex_1().min_w_0().child(
                        Input::new(&self.groups_form.rename_input)
                            .id("groups-rename-input")
                            .aria_label("New group name"),
                    ),
                )
                .child(
                    design::primary_button("groups-rename-save", "Save", cx)
                        .small()
                        .disabled(value(&self.groups_form.rename_input, cx).is_empty())
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.submit_rename_group(cx);
                        })),
                )
                .child(
                    design::button("groups-rename-cancel", "Cancel", cx)
                        .ghost()
                        .small()
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.groups_form.editing_name = false;
                            cx.notify();
                        })),
                )
                .into_any_element()
        } else {
            let current_name = group.name.clone();
            h_flex()
                .flex_1()
                .min_w_0()
                .flex_wrap()
                .gap(t.space.compact)
                .items_center()
                .child(
                    div()
                        .id("groups-page-title")
                        .test_support()
                        .truncate()
                        .sovra_text(TextRole::PageTitle, cx)
                        .child(current_name.clone()),
                )
                .when(can_manage, |row| {
                    row.child(
                        design::button("groups-rename-open", "Rename", cx)
                            .ghost()
                            .xsmall()
                            .accessibility_label("Rename this group")
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.groups_form.rename_input.update(cx, |input, cx| {
                                    input.set_value(current_name.clone(), window, cx);
                                });
                                view.groups_form.editing_name = true;
                                cx.notify();
                            })),
                    )
                })
                .into_any_element()
        };

        v_flex()
            .id("groups-header")
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label(group.name.clone())
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .gap(t.space.small)
                    .child(title_area)
                    .child(
                        design::button(
                            "groups-check-now",
                            if self.groups.network.checking {
                                "Syncing…"
                            } else {
                                "Sync"
                            },
                            cx,
                        )
                        .small()
                        .ghost()
                        .disabled(self.groups.network.checking)
                        .accessibility_label("Sync with group computers now")
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.sent_to_shown(GroupCommand::CheckNow, cx);
                        })),
                    )
                    .child(
                        design::primary_button("groups-open-invite", "+ Invite", cx)
                            .small()
                            .accessibility_label("Invite someone or add another computer")
                            .on_click(cx.listener(|view, _, window, cx| {
                                let solo_no_invites = view
                                    .groups
                                    .group
                                    .as_ref()
                                    .is_some_and(|g| g.people.len() == 1)
                                    && view.groups.pending_invites.is_empty();
                                view.groups_form.invite_mode = if solo_no_invites {
                                    InviteMode::OwnDevice
                                } else {
                                    InviteMode::LinkAndQr
                                };
                                view.groups_form.invite_modal = true;
                                view.groups_form.modal_focus.focus(window, cx);
                                cx.notify();
                            })),
                    ),
            )
            .child(
                h_flex()
                    .id("groups-connection")
                    .role(gpui_kit::Role::Status)
                    .aria_label(format!("{}. {online_summary}", reach.title()))
                    .test_support()
                    .flex_wrap()
                    .items_center()
                    .gap(t.space.small)
                    .child(status_dot(dot_color, cx))
                    .child(caption(
                        format!("{role_label} · {} · {online_summary}", reach.title()),
                        cx,
                    )),
            )
            .into_any_element()
    }
}

/// Wall-clock milliseconds for expiry labels.
pub(crate) fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}

pub(super) fn send(command: GroupCommand, cx: &mut Context<ModelsView>) {
    let _ = sent(command, cx);
}

/// Whether `command` went out. One that is about a group has to name it, with
/// [`ModelsView::sent_to_shown`] or [`sent_in`]: the runtime may be showing another
/// group by now than the page that was pressed.
pub(super) fn sent(command: GroupCommand, cx: &mut Context<ModelsView>) -> bool {
    if command.needs_a_group() {
        tracing::error!("a group command without its group was not sent");
        debug_assert!(false, "name the group of {command:?}");
        return false;
    }
    cx.global::<RuntimeClient>()
        .0
        .send(Command::Group(command))
        .is_ok()
}

/// Sends to the group that was on the page when it was drawn. Without one, nothing is sent.
pub(super) fn sent_in(
    drawn: Option<GroupId>,
    command: GroupCommand,
    cx: &mut Context<ModelsView>,
) -> bool {
    let command = Box::new(command);
    drawn.is_some_and(|group| sent(GroupCommand::In { group, command }, cx))
}

impl ModelsView {
    /// The group this page shows.
    pub(super) fn shown_group(&self) -> Option<GroupId> {
        self.groups.group.as_ref().map(|shown| shown.group)
    }

    /// Sends to the group this page shows. Another one may have been asked for since, and
    /// what was written here is not for that one.
    pub(super) fn sent_to_shown(&self, command: GroupCommand, cx: &mut Context<Self>) -> bool {
        sent_in(self.shown_group(), command, cx)
    }

    /// Answers the check of the pictures, or stops joining. The computer that lets somebody
    /// in does that for a group; the one that joins has none on its page yet.
    pub(super) fn send_for_pairing(&self, command: GroupCommand, cx: &mut Context<Self>) {
        match self.shown_group() {
            Some(group) => sent_in(Some(group), command, cx),
            None => sent(command, cx),
        };
    }
}

pub(super) fn value(input: &Entity<InputState>, cx: &Context<ModelsView>) -> String {
    input.read(cx).value().trim().to_owned()
}

pub(super) fn words(
    text: impl Into<SharedString>,
    cx: &Context<ModelsView>,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let t = design::tokens(cx);
    design::paragraph(text)
        .w_full()
        .min_w_0()
        .whitespace_normal()
        .sovra_text(TextRole::Body, cx)
        .text_color(t.text_secondary)
}

pub(super) fn heading(text: impl Into<SharedString>, cx: &Context<ModelsView>) -> gpui_kit::Div {
    div()
        .min_w_0()
        .whitespace_normal()
        .sovra_text(TextRole::Body, cx)
        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
        .child(text.into())
}

pub(super) fn status_dot(color: gpui_kit::Hsla, cx: &Context<ModelsView>) -> gpui_kit::Div {
    let t = design::tokens(cx);
    div()
        .flex_shrink_0()
        .w(t.space.small)
        .h(t.space.small)
        .rounded(t.radius.pill)
        .bg(color)
}

pub(super) fn switch_row(
    title: &'static str,
    description: impl Into<SharedString>,
    on: bool,
    control: impl IntoElement,
    cx: &Context<ModelsView>,
) -> AnyElement {
    let t = design::tokens(cx);
    h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(t.space.small)
        .p(t.space.compact)
        .sovra_surface(Surface::Subtle, cx)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(t.space.hair)
                .child(
                    h_flex()
                        .min_w_0()
                        .items_center()
                        .gap(t.space.compact)
                        .child(status_dot(
                            if on {
                                cx.theme().success
                            } else {
                                t.text_secondary
                            },
                            cx,
                        ))
                        .child(heading(title, cx)),
                )
                .child(caption(description, cx).whitespace_normal()),
        )
        .child(control)
        .into_any_element()
}

pub(super) fn shared_skill(
    name: String,
    title: String,
    description: String,
    instructions: String,
) -> sovra_core::skills::Skill {
    sovra_core::skills::Skill {
        name,
        title,
        description,
        category: "Your skills".into(),
        aliases: Vec::new(),
        kind: sovra_core::skills::SkillKind::Procedure,
        instructions,
        tools: Vec::new(),
        argument_hint: String::new(),
        requires_input: false,
        enabled: true,
        auto_apply: false,
        builtin: false,
        license: None,
        compatibility: None,
        metadata: BTreeMap::new(),
    }
}
