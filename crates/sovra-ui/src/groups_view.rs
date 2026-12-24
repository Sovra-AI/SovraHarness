//! The Groups page: what a group is, how to start or join one, and — once in a
//! group — one plain page at a time (people, invites, shared notes, helpers, asking,
//! borrowing an AI, departments, history), each saying what it is for and how to use
//! it. Plain words only: "computer", "group", "share". The wording and the rules live
//! in `sovra_core::group` (`guide` for the explanations).

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::{
    AnyElement, AppContext as _, ClipboardItem, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, div, prelude::FluentBuilder as _,
};
use sovra_core::group::{
    BENEFITS, DetailStatus, FIND_NOTES_FROM, FIND_PEOPLE_FROM, FederatedSettings, GroupCommand,
    GroupEvent, GroupId, GroupPage, HOW_IT_WORKS, InviteKind, InvitePreview, NOTES_PAGE, OpHash,
    PRIVACY_PROMISE, PairingStage, ROLE_CHOICES, Reachability, Role, SharedDetail, WHAT_IS_A_GROUP,
    check_relay, check_share, correction_targets, relay_summary, removal_warning, role_explained,
    role_name, time_left_label,
};
use sovra_core::models::ChromeKey;
use sovra_core::{Command, Timestamp};

use crate::RuntimeClient;
use crate::design::{self, FitsPane as _, SovraStyled as _, Surface, TextRole};
use crate::model_connection_editor::field;
use crate::models_view::{ModelsView, caption, pill};

/// Outside a group: which of the two paths the person picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Setup {
    /// "What would you like to do?" — nothing picked yet.
    Choose,
    Start,
    /// Joining with a link someone sent.
    JoinLink,
    /// Joining with six numbers read out in the same room.
    JoinCode,
}

/// The text boxes and choices on the Groups page.
/// Which way into a group was pressed and is still under way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Starting {
    Create,
    Join,
}

/// A list of people to tick that can be shown in full.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Picker {
    Audience,
    Circle,
}

/// Keep in-progress work in memory with its original audience while switching
/// groups. Never let a private note reappear under another group's Everyone.
struct GroupDrafts {
    note: String,
    with: Option<sovra_core::group::PersonId>,
    department: Option<OpHash>,
    shared: Option<NoteDraft>,
    question: String,
    invitee: String,
    role: Role,
}

pub(crate) struct GroupsForm {
    draft_group: Option<GroupId>,
    drafts: std::collections::BTreeMap<GroupId, GroupDrafts>,
    group_name: Entity<InputState>,
    your_name: Entity<InputState>,
    computer_name: Entity<InputState>,
    join_link: Entity<InputState>,
    /// Redraws as the link is pasted, so the page can say what it is an invite to.
    _link_changes: gpui_kit::Subscription,
    /// "Find a person" in a large group, and "Search the notes".
    find_person: Entity<InputState>,
    find_note: Entity<InputState>,
    _find_changes: [gpui_kit::Subscription; 2],
    /// How many notes are on the page; "Show more" adds a page.
    notes_shown: usize,
    invite_name: Entity<InputState>,
    /// What the person being invited will be able to do. Member unless changed.
    invite_role: Role,
    /// The note being corrected, and the right words being typed for it.
    correcting: Option<OpHash>,
    correction: Entity<InputState>,
    /// A correction sent for this note and not yet seen saved: the words stay.
    correction_sent: Option<OpHash>,
    /// "Use my own relay": the address being typed.
    relay: Entity<InputState>,
    _edit_changes: [gpui_kit::Subscription; 3],
    /// "Try again" was pressed while Groups could not start.
    retrying: bool,
    share: Entity<InputState>,
    _share_changes: gpui_kit::Subscription,
    pending_note: Option<(NoteDraft, std::collections::BTreeSet<OpHash>)>,
    /// A share that a problem interrupted. The problem may have been about
    /// something else, so the note is still recognised if it turns up saved.
    unsettled_note: Option<(NoteDraft, std::collections::BTreeSet<OpHash>)>,
    /// The same for a correction.
    unsettled_correction: Option<OpHash>,
    shared_note: Option<NoteDraft>,
    /// "Start the group" or "Join the group" by numbers was pressed and has not
    /// ended yet.
    starting: Option<Starting>,
    /// The question sent to the group and not yet answered.
    asking: Option<String>,
    /// The circle sent to be saved; its name and ticks stay until it is.
    circle_sent: Option<(
        sovra_core::swarm::department::DepartmentId,
        String,
        std::collections::BTreeSet<sovra_core::group::PersonId>,
    )>,
    /// Why "Save circle" did nothing.
    circle_problem: Option<&'static str>,
    /// The relay address sent to be kept; it stays typed until it is.
    relay_sent: Option<String>,
    /// Boxes to empty at the next draw, once the runtime has kept what they held.
    clear: Vec<(Entity<InputState>, String)>,
    /// How many people the roster shows before "Show more".
    people_shown: usize,
    /// "Show everyone" was pressed above the share box, or in the circle form.
    whole_lists: std::collections::BTreeSet<Picker>,
    ask: Entity<InputState>,
    join_code: Entity<InputState>,
    /// Share with the whole group (`None`) or just this person.
    share_with: Option<sovra_core::group::PersonId>,
    /// Or just this department (takes precedence when set).
    share_department: Option<OpHash>,
    department_name: Entity<InputState>,
    /// People ticked for the department being made.
    department_members: std::collections::BTreeSet<sovra_core::group::PersonId>,
    /// Which person or computer is waiting for "Yes, remove".
    confirm_remove: Option<String>,
    /// "Leave this group" waits for a second, explicit "Yes, leave".
    confirm_leave: bool,
    copy_pending: bool,
    copied_link: Option<String>,
    pub(crate) setup: Setup,
    /// The page inside a group; `None` follows [`GroupsView::starting_page`].
    pub(crate) page: Option<GroupPage>,
    /// Sections the person has opened.
    open: std::collections::BTreeSet<Panel>,
}

#[derive(Clone, PartialEq, Eq)]
struct NoteDraft {
    text: String,
    space: sovra_core::group::Space,
}

/// Parts of the page that stay folded until someone asks for them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Panel {
    Switcher,
    Connection,
    /// Overview and the current group’s getting started checklist.
    Explain,
    /// "More…" shows the rarely used pages beside the everyday four.
    MorePages,
    /// "More ways to invite": an admin link and adding your own computers.
    MoreInvite,
    /// Numbered steps for the open page.
    HowTo,
    /// "Relay settings…" under the connection card.
    Relay,
}

/// How many people the roster shows before "Show more".
const PEOPLE_PAGE: usize = 20;
/// How many names a picker offers before "Show everyone".
const PICKER_NAMES: usize = 12;

impl GroupsForm {
    /// Ends the wait for `which`, leaving the other kind of start alone.
    fn stop(&mut self, which: Starting) {
        if self.starting == Some(which) {
            self.starting = None;
        }
    }

    /// Pending actions belong to the previous group. Drafts and their
    /// recipients switch together before the next draw in `settle_group_inputs`.
    fn reset_for_another_group(&mut self) {
        self.confirm_leave = false;
        self.confirm_remove = None;
        self.department_members.clear();
        self.correcting = None;
        self.correction_sent = None;
        self.unsettled_correction = None;
        self.pending_note = None;
        self.unsettled_note = None;
        self.asking = None;
        self.circle_sent = None;
        self.circle_problem = None;
        self.notes_shown = NOTES_PAGE;
        self.people_shown = PEOPLE_PAGE;
        self.whole_lists.clear();
        self.open.clear();
        self.page = None;
    }

    fn is_open(&self, panel: Panel) -> bool {
        self.open.contains(&panel)
    }

    fn toggle(&mut self, panel: Panel) {
        if !self.open.remove(&panel) {
            self.open.insert(panel);
        }
    }
}

impl GroupsForm {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<ModelsView>) -> Self {
        let input =
            |placeholder: &'static str, window: &mut Window, cx: &mut Context<ModelsView>| {
                cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
            };
        let share = input("For example: The boiler service is on 12 March", window, cx);
        let share_changes = cx.subscribe_in(&share, window, |_, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let join_link = input("Paste the link that starts with sovra://join", window, cx);
        let link_changes =
            cx.subscribe_in(&join_link, window, |_, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            });
        let find_person = input("Type a name, like Grandad", window, cx);
        let find_note = input("Type a word, like boiler or dentist", window, cx);
        let redraw =
            |input: &Entity<InputState>, window: &mut Window, cx: &mut Context<ModelsView>| {
                cx.subscribe_in(input, window, |view, _, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        // A new search starts from the first page again.
                        view.groups_form.notes_shown = NOTES_PAGE;
                        view.groups_form.people_shown = PEOPLE_PAGE;
                        cx.notify();
                    }
                })
            };
        let find_changes = [
            redraw(&find_person, window, cx),
            redraw(&find_note, window, cx),
        ];
        let correction = input("The right words", window, cx);
        let relay = input("For example: https://relay.example.com", window, cx);
        let notify =
            |input: &Entity<InputState>, window: &mut Window, cx: &mut Context<ModelsView>| {
                cx.subscribe_in(input, window, |_, _, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                })
            };
        let ask = input("For example: Who is our dentist?", window, cx);
        let edit_changes = [
            notify(&correction, window, cx),
            notify(&relay, window, cx),
            notify(&ask, window, cx),
        ];
        Self {
            draft_group: None,
            drafts: std::collections::BTreeMap::new(),
            invite_role: Role::Member,
            correcting: None,
            correction,
            correction_sent: None,
            relay,
            _edit_changes: edit_changes,
            retrying: false,
            find_person,
            find_note,
            _find_changes: find_changes,
            notes_shown: NOTES_PAGE,
            group_name: input("For example: Family", window, cx),
            your_name: input("For example: Mum", window, cx),
            computer_name: input("For example: Mum's laptop", window, cx),
            join_link,
            _link_changes: link_changes,
            invite_name: input("For example: Grandad", window, cx),
            share,
            _share_changes: share_changes,
            pending_note: None,
            unsettled_note: None,
            unsettled_correction: None,
            shared_note: None,
            starting: None,
            asking: None,
            circle_sent: None,
            circle_problem: None,
            relay_sent: None,
            clear: Vec::new(),
            people_shown: PEOPLE_PAGE,
            whole_lists: std::collections::BTreeSet::new(),
            ask,
            join_code: input("For example: 123 456", window, cx),
            share_with: None,
            share_department: None,
            department_name: input("For example: Kids, or Legal", window, cx),
            department_members: std::collections::BTreeSet::new(),
            confirm_remove: None,
            confirm_leave: false,
            copy_pending: false,
            copied_link: None,
            setup: Setup::Choose,
            page: None,
            open: std::collections::BTreeSet::new(),
        }
    }
}

fn value(input: &Entity<InputState>, cx: &Context<ModelsView>) -> String {
    input.read(cx).value().trim().to_owned()
}

fn send(command: GroupCommand, cx: &mut Context<ModelsView>) {
    let _ = cx.global::<RuntimeClient>().0.send(Command::Group(command));
}

/// [`send`], saying whether the runtime took the command.
fn sent(command: GroupCommand, cx: &mut Context<ModelsView>) -> bool {
    cx.global::<RuntimeClient>()
        .0
        .send(Command::Group(command))
        .is_ok()
}

/// A small coloured dot beside words that say the same thing ("Online now"), so
/// the colour is a quick glance and never the only signal.
fn status_dot(color: gpui_kit::Hsla, cx: &gpui_kit::App) -> gpui_kit::Div {
    let t = design::tokens(cx);
    div()
        .w(t.graph.timeline_dot)
        .h(t.graph.timeline_dot)
        .flex_shrink_0()
        .rounded(t.radius.pill)
        .bg(color)
}

fn status_label(detail: &SharedDetail) -> Option<&'static str> {
    if detail.from_former_member {
        return Some("From someone no longer in the group — not used");
    }
    match detail.status {
        DetailStatus::Current => None,
        DetailStatus::Replaced { .. } => Some("Corrected — not used"),
        DetailStatus::Disputed { .. } => Some("People disagree — both are shown"),
        DetailStatus::Withdrawn => Some("No longer shared"),
        DetailStatus::Redacted => Some("Erased"),
    }
}

/// A short heading inside a page.
fn heading(text: impl Into<SharedString>, cx: &gpui_kit::App) -> gpui_kit::Div {
    div()
        .whitespace_normal()
        .sovra_text(TextRole::Body, cx)
        .child(text.into())
}

/// Plain sentences that should wrap, not truncate.
fn words(text: impl Into<SharedString>, cx: &gpui_kit::App) -> gpui_kit::Div {
    caption(text, cx).w_full().min_w_0().whitespace_normal()
}

/// An example is an editable, undoable starting point. Never replace a
/// draft, even if text arrived since the button was drawn.
fn draft_examples(
    input: &Entity<InputState>,
    examples: [(&'static str, &'static str, &'static str); 2],
    cx: &mut Context<ModelsView>,
) -> Option<AnyElement> {
    if !input.read(cx).value().is_empty() {
        return None;
    }
    let t = design::tokens(cx);
    let mut row = h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .gap(t.space.compact)
        .child(caption("Try an example", cx));
    for (id, label, example) in examples {
        let input = input.clone();
        row = row.child(
            design::button(id, label, cx)
                .small()
                .accessibility_label(format!("{label}. Fill in an example. {example}"))
                .on_click(cx.listener(move |_, _, window, cx| {
                    input.update(cx, |state, cx| {
                        if state.value().is_empty() {
                            state.replace_all(example, window, cx);
                        }
                        state.focus(window, cx);
                    });
                    cx.notify();
                })),
        );
    }
    Some(row.into_any_element())
}

/// "1  Do this", "2  Then this": numbered steps anyone can follow.
fn numbered(id: &'static str, steps: &[&'static str], cx: &gpui_kit::App) -> AnyElement {
    let t = design::tokens(cx);
    v_flex()
        .id(id)
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.compact)
        .children(steps.iter().enumerate().map(|(index, step)| {
            h_flex()
                .w_full()
                .min_w_0()
                .items_start()
                .gap(t.space.small)
                .child(pill(format!("{}", index + 1), cx).flex_shrink_0())
                .child(words(*step, cx).flex_1())
        }))
        .into_any_element()
}

/// A setting that is on or off, said in words with one button to change it.
fn switch_row(
    title: &'static str,
    detail: &'static str,
    on: bool,
    button: Button,
    cx: &gpui_kit::App,
) -> gpui_kit::Div {
    let t = design::tokens(cx);
    h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap(t.space.small)
        .p(t.space.compact)
        .sovra_surface(Surface::Subtle, cx)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(t.space.hair)
                .child(heading(title, cx))
                .child(words(detail, cx)),
        )
        .child(
            h_flex()
                .flex_shrink_0()
                .items_center()
                .gap(t.space.small)
                .child(pill(if on { "On" } else { "Off" }, cx))
                .child(button.small().selected(on)),
        )
}

/// A stable id for one role's button in a role picker.
const fn role_id(role: Role) -> &'static str {
    match role {
        Role::Admin => "admin",
        Role::Member => "member",
        Role::Viewer => "viewer",
        Role::Contributor => "contributor",
    }
}

/// "What can they do?": one button per role, the chosen one selected, and one
/// plain sentence saying what the chosen role allows. Used on each person and
/// in the invite form, so the choice looks and reads the same everywhere.
fn role_picker(
    id: (&'static str, usize),
    question: &str,
    chosen: Role,
    cx: &mut Context<ModelsView>,
    choose: impl Fn(Role, &mut ModelsView, &mut Context<ModelsView>) + Clone + 'static,
) -> AnyElement {
    let t = design::tokens(cx);
    let (prefix, index) = id;
    let mut buttons = h_flex()
        .id(SharedString::from(format!("{prefix}-choices-{index}")))
        .role(gpui_kit::Role::Group)
        .aria_label(question.to_owned())
        .test_support()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .gap(t.space.small);
    for role in ROLE_CHOICES {
        let choose = choose.clone();
        buttons = buttons.child(
            design::button(
                SharedString::from(format!("{prefix}-{}-{index}", role_id(role))),
                role_name(role),
                cx,
            )
            .small()
            .selected(role == chosen)
            .toggled(role == chosen)
            .accessibility_label(format!("{}: {}", role_name(role), role_explained(role)))
            .on_click(cx.listener(move |view, _, _, cx| {
                if role != chosen {
                    choose(role, view, cx);
                }
                cx.notify();
            })),
        );
    }
    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.compact)
        .child(caption(question.to_owned(), cx))
        .child(buttons)
        .child(
            words(role_explained(chosen), cx)
                .id(SharedString::from(format!("{prefix}-explained-{index}")))
                .role(gpui_kit::Role::Status)
                .aria_label(role_explained(chosen))
                .test_support(),
        )
        .into_any_element()
}

impl ModelsView {
    pub(crate) fn apply_group_event(&mut self, event: GroupEvent, cx: &mut Context<Self>) {
        self.reset_when_the_group_changes(&event);
        if let GroupEvent::Knowledge(details) = &event {
            let me = self.groups.this_computer;
            let saved = |waiting: &Option<(NoteDraft, std::collections::BTreeSet<OpHash>)>| {
                waiting.as_ref().is_some_and(|(draft, before)| {
                    details.iter().any(|detail| {
                        Some(detail.author) == me
                            && detail.text == draft.text
                            && detail.space == draft.space
                            && !before.contains(&detail.id)
                    })
                })
            };
            let form = &mut self.groups_form;
            if saved(&form.pending_note) {
                form.shared_note = form.pending_note.take().map(|(draft, _)| draft);
                form.unsettled_note = None;
                self.groups.problem = None;
            } else if saved(&form.unsettled_note) {
                // The problem shown meanwhile was about something else: the note
                // was saved, so pressing Share again would make a second one.
                form.shared_note = form.unsettled_note.take().map(|(draft, _)| draft);
            }
        }
        if matches!(event, GroupEvent::Problem(_) | GroupEvent::LeftGroup) {
            let form = &mut self.groups_form;
            // The words stay in the box to try again. The share is remembered in
            // case this problem was not about it and the note is saved after all.
            if let Some(pending) = form.pending_note.take() {
                form.unsettled_note = Some(pending);
            }
            if let Some(sent) = form.correction_sent.take() {
                form.unsettled_correction = Some(sent);
            }
            form.starting = None;
            form.asking = None;
            form.circle_sent = None;
            form.relay_sent = None;
        }
        if let GroupEvent::Knowledge(details) = &event {
            let me = self.groups.this_computer;
            let saved = |old: Option<OpHash>| {
                old.is_some_and(|old| {
                    details
                        .iter()
                        .any(|detail| Some(detail.author) == me && detail.replaces.contains(&old))
                })
            };
            let form = &mut self.groups_form;
            if saved(form.correction_sent) || saved(form.unsettled_correction) {
                // Saved: the corrected note is in the list now.
                let old = form.correction_sent.take().or(form.unsettled_correction);
                form.unsettled_correction = None;
                if form.correcting == old {
                    form.correcting = None;
                }
            }
        }
        self.settle_sent_forms(&event);
        if matches!(
            event,
            GroupEvent::Unavailable(_) | GroupEvent::Loaded { .. }
        ) {
            self.groups_form.retrying = false;
        }
        if matches!(event, GroupEvent::LeftGroup) {
            self.groups_form.shared_note = None;
            self.groups_form.unsettled_note = None;
            self.groups_form.unsettled_correction = None;
        }
        if let GroupEvent::InviteReady { link, .. } = &event {
            if self.groups_form.copy_pending {
                cx.write_to_clipboard(ClipboardItem::new_string(link.clone()));
                self.groups_form.copied_link = Some(link.clone());
            }
            self.groups_form.copy_pending = false;
        } else if matches!(
            event,
            GroupEvent::Problem(_) | GroupEvent::LeftGroup | GroupEvent::Loaded { .. }
        ) {
            self.groups_form.copy_pending = false;
            self.groups_form.copied_link = None;
        }
        if matches!(
            event,
            GroupEvent::InviteReady { .. } | GroupEvent::ShortCodeReady { .. }
        ) {
            // The person just asked for it; keep the link or the six numbers in view.
            self.groups_form.page = Some(GroupPage::Invite);
        }
        if matches!(event, GroupEvent::LeftGroup) {
            self.groups_form.setup = Setup::Choose;
            self.groups_form.page = None;
            self.groups_form.confirm_leave = false;
        }
        self.groups.apply(event);
        cx.notify();
    }

    /// A "Leave this group?" question, a chosen person or ticked circle members
    /// belong to the group they were made in, never to the one shown next.
    fn reset_when_the_group_changes(&mut self, event: &GroupEvent) {
        let loaded = self.groups.group.as_ref().map(|group| group.group);
        let shown = |list: &[sovra_core::group::GroupSummary]| {
            list.iter()
                .find(|group| group.shown)
                .map(|group| group.group)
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

    /// Forms keep what was typed until the runtime has kept it; this notices that
    /// it has, and queues the boxes to be emptied at the next draw.
    fn settle_sent_forms(&mut self, event: &GroupEvent) {
        let form = &mut self.groups_form;
        match event {
            GroupEvent::Loaded { .. } | GroupEvent::Unavailable(_) | GroupEvent::Memberships(_) => {
                form.starting = None;
            }
            GroupEvent::Changed(group) => {
                form.stop(Starting::Create);
                // Any change of the roster answers the save; the form is emptied
                // only when the circle is there as it was sent.
                if let Some((slug, name, members)) = form.circle_sent.take()
                    && group
                        .departments
                        .values()
                        .any(|circle| circle.slug == slug && circle.members == members)
                {
                    form.clear.push((form.department_name.clone(), name));
                }
            }
            GroupEvent::Pairing(step) => {
                if matches!(
                    step,
                    sovra_core::group::PairingStep::Admitted { .. }
                        | sovra_core::group::PairingStep::Failed(_)
                        | sovra_core::group::PairingStep::Cancel
                ) {
                    form.stop(Starting::Join);
                }
            }
            GroupEvent::Relay(relay) => {
                if let Some(sent) = form.relay_sent.take()
                    && Some(&sent) == relay.as_ref()
                {
                    form.clear.push((form.relay.clone(), sent));
                }
            }
            GroupEvent::Answers { question, .. } => {
                if let Some(asked) = form.asking.take()
                    && &asked == question
                {
                    form.clear.push((form.ask.clone(), asked));
                }
            }
            _ => {}
        }
    }

    /// Empties the boxes whose words the runtime has now kept, unless the person
    /// has typed something else there since.
    pub(crate) fn settle_group_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let form = &mut self.groups_form;
        for (input, kept) in std::mem::take(&mut form.clear) {
            if input.read(cx).value().trim() != kept {
                continue;
            }
            input.update(cx, |input, cx| input.set_value("", window, cx));
            if input == form.department_name {
                form.department_members.clear();
            }
        }

        let current = self.groups.group.as_ref().map(|group| group.group);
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
                    shared: form.shared_note.take(),
                    question: form.ask.read(cx).value().to_string(),
                    invitee: form.invite_name.read(cx).value().to_string(),
                    role: form.invite_role,
                },
            );
        }
        form.draft_group = current;
        let saved = current.and_then(|group| form.drafts.remove(&group));
        form.share_with = saved.as_ref().and_then(|draft| draft.with);
        form.share_department = saved.as_ref().and_then(|draft| draft.department);
        form.invite_role = saved.as_ref().map_or(Role::Member, |draft| draft.role);
        // Reset undo history with the form, so Undo can't recover words from
        // a different group. Programmatic set_value does not emit Change.
        for (input, text) in [
            (&form.share, saved.as_ref().map(|draft| draft.note.as_str())),
            (
                &form.ask,
                saved.as_ref().map(|draft| draft.question.as_str()),
            ),
            (
                &form.invite_name,
                saved.as_ref().map(|draft| draft.invitee.as_str()),
            ),
        ] {
            input.update(cx, |input, cx| {
                input.set_value(text.unwrap_or_default().to_owned(), window, cx);
            });
        }
        form.shared_note = saved.and_then(|draft| draft.shared);
        form.drafts.retain(|id, _| {
            self.groups
                .memberships
                .iter()
                .any(|group| group.group == *id)
        });
    }

    /// Opens a group task directly, including from Skills and Getting started.
    pub(crate) fn open_group_page(&mut self, page: GroupPage, cx: &mut Context<Self>) {
        self.groups_form.page = Some(page);
        for panel in [Panel::Explain, Panel::HowTo, Panel::Switcher] {
            self.groups_form.open.remove(&panel);
        }
        cx.notify();
    }

    fn create_and_copy_invite(&mut self, command: GroupCommand, cx: &mut Context<Self>) {
        // Clipboard ownership follows this explicit click, never an unsolicited group event.
        self.groups_form.copy_pending = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Group(command))
            .is_ok();
        self.groups_form.copied_link = None;
        cx.notify();
    }

    fn current_page(&self) -> GroupPage {
        self.groups_form
            .page
            .unwrap_or_else(|| self.groups.starting_page())
    }

    /// The whole Groups tab: a centred, scrolling reading column.
    pub(crate) fn render_groups_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let title = design::chrome(cx, ChromeKey::NavGroups);
        let column = v_flex()
            .id("groups-column")
            .test_support()
            .w_full()
            .max_w(t.layout.reading_width)
            .min_w_0()
            .mx_auto()
            .flex_shrink_0()
            .gap(t.space.medium)
            .when(self.groups.group.is_none(), |column| {
                column.child(
                    design::page_header(
                        title,
                        "Share notes, lists and questions with people you trust in Sovra. Your WhatsApp chats stay separate.",
                        cx,
                    )
                    .id("groups-page-title")
                    .test_support()
                    .aria_label(title),
                )
            })
            .child(self.render_groups_body(cx));
        v_flex()
            .id("sovra-groups-view")
            .test_support()
            .size_full()
            .min_w_0()
            .min_h_0()
            .p(t.space.large)
            .child(
                v_flex()
                    .id("groups-scroll")
                    .test_support()
                    .role(gpui_kit::Role::ScrollView)
                    .aria_label("Groups")
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .items_center()
                    .overflow_y_scroll()
                    .child(column),
            )
            .into_any_element()
    }

    fn render_groups_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let view = &self.groups;
        let mut body = v_flex()
            .id("settings-groups")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.medium);
        if let Some(problem) = &view.problem {
            body = body.child(
                div()
                    .id("groups-problem")
                    .role(gpui_kit::Role::Status)
                    .aria_label(problem.message().to_owned())
                    .test_support()
                    .w_full()
                    .whitespace_normal()
                    .p(t.space.compact)
                    .sovra_surface(Surface::Subtle, cx)
                    .sovra_text(TextRole::Body, cx)
                    .text_color(cx.theme().danger)
                    .child(problem.message().to_owned()),
            );
        }
        if let Some(why) = &view.unavailable {
            return body
                .child(self.render_unavailable(why, cx))
                .into_any_element();
        }
        if !view.loaded {
            return body
                .child(caption("Getting your group ready…", cx))
                .into_any_element();
        }
        if let Some(notice) = &view.notice {
            body = body.child(
                h_flex()
                    .id("groups-notice")
                    .role(gpui_kit::Role::Status)
                    .aria_label(notice.clone())
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .gap(t.space.small)
                    .p(t.space.compact)
                    .sovra_surface(Surface::Subtle, cx)
                    .border_1()
                    .border_color(cx.theme().success)
                    .child(words(notice.clone(), cx).flex_1().min_w_0())
                    .child(
                        design::button("groups-notice-dismiss", "OK", cx)
                            .small()
                            .accessibility_label("Hide this message")
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.groups.notice = None;
                                cx.notify();
                            })),
                    ),
            );
        }
        if let Some(check) = self.render_picture_check(cx) {
            body = body.child(check);
        }
        if view.group.is_none() {
            body = body.child(self.render_setup(cx));
            if !view.memberships.is_empty() {
                body = body.child(self.render_switcher(cx));
            }
            if self.groups_form.setup == Setup::Choose {
                body = body.child(h_flex().child(self.groups_help_button(cx)));
                if self.groups_form.is_open(Panel::Explain) {
                    body = body.child(Self::render_explainer(cx));
                }
            }
            return body.into_any_element();
        }
        body = body.child(self.render_group_header(cx));
        if self.groups_form.is_open(Panel::Explain) {
            if let Some(steps) = Self::render_first_steps(self.groups.first_steps(), cx) {
                body = body.child(steps);
            }
            body = body.child(Self::render_explainer(cx));
        }
        body.child(self.render_page_tabs(cx))
            .child(self.render_group_page(self.current_page(), cx))
            .into_any_element()
    }

    /// Groups can't start on this computer: what is wrong, what to do, and one
    /// button to try again once it is fixed.
    fn render_unavailable(
        &self,
        why: &sovra_core::group::GroupProblem,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let retrying = self.groups_form.retrying;
        v_flex()
            .id("groups-unavailable")
            .role(gpui_kit::Role::Status)
            .aria_label(format!(
                "Groups can't start on this computer yet. {}",
                why.message()
            ))
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .p(t.space.medium)
            .sovra_surface(Surface::Subtle, cx)
            .border_1()
            .border_color(cx.theme().warning)
            .child(heading("Groups can't start on this computer yet", cx))
            .child(
                words(why.message().to_owned(), cx)
                    .id("groups-unavailable-why")
                    .aria_label(why.message().to_owned())
                    .test_support(),
            )
            .child(words(
                "Nothing is lost: your groups and notes are kept, and everything else in Sovra works as usual.",
                cx,
            ))
            .child(
                h_flex().child(
                    design::primary_button(
                        "groups-try-again",
                        if retrying { "Trying again…" } else { "Try again" },
                        cx,
                    )
                    .accessibility_label("Try to start Groups again")
                    .disabled(retrying)
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.groups_form.retrying = cx
                            .global::<RuntimeClient>()
                            .0
                            .send(Command::Group(GroupCommand::Load))
                            .is_ok();
                        cx.notify();
                    })),
                ),
            )
            .into_any_element()
    }

    fn groups_help_button(&self, cx: &mut Context<Self>) -> Button {
        let open = self.groups_form.is_open(Panel::Explain);
        design::button(
            "groups-explain",
            if open { "Hide help" } else { "Groups help" },
            cx,
        )
        .small()
        .ghost()
        .toggled(open)
        .on_click(cx.listener(|view, _, _, cx| {
            view.groups_form.toggle(Panel::Explain);
            cx.notify();
        }))
    }

    /// Show the current group once. Even a long list of other groups shouldn't
    /// push the active group's tools out of reach.
    fn render_switcher(&self, cx: &mut Context<Self>) -> AnyElement {
        let view = &self.groups;
        let t = design::tokens(cx);
        let setting_up = view.group.is_none();
        let expanded = setting_up || self.groups_form.is_open(Panel::Switcher);
        let mut row = h_flex()
            .id("groups-switcher")
            .role(gpui_kit::Role::Group)
            .aria_label("Your groups")
            .test_support()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap(t.space.compact);
        if setting_up {
            row = row.child(words("Back to your groups", cx));
        } else {
            if view.memberships.len() > 1 {
                let unread: usize = view
                    .memberships
                    .iter()
                    .filter(|group| !group.shown)
                    .map(|group| group.new)
                    .sum();
                let label = if expanded {
                    "Hide groups".to_owned()
                } else if unread > 0 {
                    format!("Switch group · {unread} new")
                } else {
                    "Switch group".to_owned()
                };
                row = row.child(
                    design::button("groups-switch-toggle", label, cx)
                        .small()
                        .toggled(expanded)
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.groups_form.toggle(Panel::Switcher);
                            cx.notify();
                        })),
                );
            }
            row = row
                .child(
                    design::button("groups-start-another", "Start or join", cx)
                        .small()
                        .accessibility_label("Start or join another group")
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.groups_form.setup = Setup::Choose;
                            send(GroupCommand::StartAnother, cx);
                        })),
                )
                .child(self.groups_help_button(cx));
        }
        if expanded {
            row = row.child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.small)
                    .children(view.memberships.iter().enumerate().map(|(index, group)| {
                        let id = group.group;
                        design::button(("groups-switch", index), "", cx)
                            .small()
                            .h_auto()
                            .py(t.space.compact)
                            .prefer_width(t.layout.content_min_width / 2.)
                            .child(div().min_w_0().whitespace_normal().child(group.label()))
                            .selected(group.shown)
                            .toggled(group.shown)
                            .accessibility_label(group.spoken())
                            .on_click(cx.listener(move |view, _, _, cx| {
                                if view
                                    .groups
                                    .memberships
                                    .iter()
                                    .any(|g| g.group == id && !g.shown)
                                {
                                    send(GroupCommand::Switch { group: id }, cx);
                                }
                            }))
                    })),
            );
        }
        row.into_any_element()
    }

    fn render_explainer(cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        v_flex()
            .id("groups-intro")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .p(t.space.medium)
            .sovra_surface(Surface::Matte, cx)
            .child(
                div()
                    .sovra_text(TextRole::SectionTitle, cx)
                    .child("How groups work"),
            )
            .child(words(WHAT_IS_A_GROUP, cx))
            .child(
                v_flex()
                    .id("groups-benefits")
                    .test_support()
                    .w_full()
                    .gap(t.space.compact)
                    .children(BENEFITS.iter().map(|benefit| {
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_start()
                            .gap(t.space.small)
                            .p(t.space.compact)
                            .sovra_surface(Surface::Subtle, cx)
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .sovra_text(TextRole::SectionTitle, cx)
                                    .child(benefit.icon),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(t.space.hair)
                                    .child(heading(benefit.title, cx))
                                    .child(words(benefit.example, cx)),
                            )
                    })),
            )
            .child(numbered("groups-how-it-works", &HOW_IT_WORKS, cx))
            .child(
                div()
                    .id("groups-privacy")
                    .test_support()
                    .w_full()
                    .whitespace_normal()
                    .p(t.space.compact)
                    .sovra_surface(Surface::Subtle, cx)
                    .sovra_text(TextRole::Caption, cx)
                    .child(format!("🔒 {PRIVACY_PROMISE}")),
            )
    }

    /// Outside a group: pick a path, then fill in one short form.
    fn render_setup(&self, cx: &mut Context<Self>) -> AnyElement {
        match self.groups_form.setup {
            Setup::Choose => Self::render_choose(cx).into_any_element(),
            Setup::Start => self.render_start_group(cx).into_any_element(),
            Setup::JoinLink | Setup::JoinCode => self.render_join_group(cx).into_any_element(),
        }
    }

    fn render_choose(cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        v_flex()
            .id("groups-choose")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .p(t.space.medium)
            .sovra_surface(Surface::Matte, cx)
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        v_flex()
                            .id("groups-start")
                            .test_support()
                            .prefer_width(t.layout.content_min_width / 2.)
                            .gap(t.space.small)
                            .child(
                                design::primary_button(
                                    "groups-choose-start",
                                    "Start a new group",
                                    cx,
                                )
                                .on_click(cx.listener(
                                    |view, _, _, cx| {
                                        view.groups_form.setup = Setup::Start;
                                        view.groups_form.open.remove(&Panel::Explain);
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(words("Give your group a name, then invite people.", cx)),
                    )
                    .child(
                        v_flex()
                            .id("groups-join")
                            .test_support()
                            .prefer_width(t.layout.content_min_width / 2.)
                            .gap(t.space.small)
                            .child(
                                design::button("groups-choose-join", "Join a group", cx).on_click(
                                    cx.listener(|view, _, _, cx| {
                                        view.groups_form.setup = Setup::JoinLink;
                                        view.groups_form.open.remove(&Panel::Explain);
                                        cx.notify();
                                    }),
                                ),
                            )
                            .child(words("Use an invite link or a six-digit code.", cx)),
                    ),
            )
    }

    fn back_to_choose(cx: &mut Context<Self>) -> Button {
        design::button("groups-setup-back", "Back", cx)
            .small()
            .accessibility_label("Back to start or join")
            .on_click(cx.listener(|view, _, _, cx| {
                view.groups_form.setup = Setup::Choose;
                // Going back is a fresh start: no button stays "in progress".
                view.groups_form.starting = None;
                cx.notify();
            }))
    }

    fn render_start_group(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let form = &self.groups_form;
        v_flex()
            .id("groups-start-form")
            .test_support()
            .w_full()
            .gap(t.space.medium)
            .p(t.space.medium)
            .sovra_surface(Surface::Matte, cx)
            .child(
                div()
                    .sovra_text(TextRole::SectionTitle, cx)
                    .child("Start a new group"),
            )
            .child(words(
                "You can invite people after you create the group.",
                cx,
            ))
            .child(field(
                "groups-start-name",
                "1. What should the group be called?",
                &form.group_name,
                "Everyone in the group sees this name.",
                cx,
            ))
            .child(field(
                "groups-start-your-name",
                "2. What's your name?",
                &form.your_name,
                "This is how the others will see you.",
                cx,
            ))
            .child(field(
                "groups-start-computer-name",
                "3. What do you call this computer?",
                &form.computer_name,
                "So you can tell your computers apart later.",
                cx,
            ))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        design::primary_button(
                            "groups-create",
                            if form.starting == Some(Starting::Create) {
                                "Starting…"
                            } else {
                                "Start the group"
                            },
                            cx,
                        )
                        .disabled(form.starting == Some(Starting::Create))
                        .on_click(cx.listener(|view, _, _, cx| {
                            // A second press before the group appears would start a second group.
                            if view.groups_form.starting.is_some() {
                                return;
                            }
                            let form = &view.groups_form;
                            let command = GroupCommand::Create {
                                name: value(&form.group_name, cx),
                                your_name: value(&form.your_name, cx),
                                computer_name: value(&form.computer_name, cx),
                            };
                            view.groups_form.starting =
                                sent(command, cx).then_some(Starting::Create);
                            cx.notify();
                        })),
                    )
                    .child(Self::back_to_choose(cx)),
            )
    }

    fn render_join_group(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let form = &self.groups_form;
        let by_code = form.setup == Setup::JoinCode;
        let waiting = self.groups.join_waiting.clone();
        let joining = matches!(self.groups.pairing, PairingStage::Connecting)
            || waiting.is_some()
            || (by_code && form.starting == Some(Starting::Join));
        let now = Timestamp(now_millis());
        let preview = (!by_code)
            .then(|| InvitePreview::of(&value(&form.join_link, cx), now))
            .flatten();
        let link_is_bad = matches!(preview, Some(Err(_)));
        let way = |id: &'static str, label: &'static str, setup: Setup, cx: &mut Context<Self>| {
            design::button(id, label, cx)
                .small()
                .selected(form.setup == setup)
                .toggled(form.setup == setup)
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.groups_form.setup = setup;
                    cx.notify();
                }))
        };
        let mut join = v_flex()
            .id("groups-join-form")
            .test_support()
            .w_full()
            .gap(t.space.medium)
            .p(t.space.medium)
            .sovra_surface(Surface::Matte, cx)
            .child(
                div()
                    .sovra_text(TextRole::SectionTitle, cx)
                    .child("Join a group"),
            )
            .child(heading("How did they invite you?", cx))
            .child(
                h_flex()
                    .id("groups-join-way")
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(way(
                        "groups-join-way-link",
                        "Invite link",
                        Setup::JoinLink,
                        cx,
                    ))
                    .child(way(
                        "groups-join-way-code",
                        "We're in the same room",
                        Setup::JoinCode,
                        cx,
                    )),
            );
        join = if by_code {
            join.child(field(
                "groups-join-code",
                "1. Type the six numbers from their screen",
                &form.join_code,
                "On their computer they open Groups → Invite someone and press They're sitting next to me. Both computers need to be on the same Wi-Fi.",
                cx,
            ))
        } else {
            let link = field(
                "groups-join-link",
                "1. Paste the invite link",
                &form.join_link,
                "Copy the whole link from their message or email, then paste it here. It works from anywhere with internet.",
                cx,
            );
            // Say what the link is before anyone presses Join.
            join.child(match &preview {
                None => link,
                Some(Ok(invite)) => link.child(
                    div()
                        .id("groups-join-preview")
                        .role(gpui_kit::Role::Status)
                        .aria_label(invite.sentence(now))
                        .test_support()
                        .w_full()
                        .whitespace_normal()
                        .p(t.space.compact)
                        .sovra_surface(Surface::Subtle, cx)
                        .sovra_text(TextRole::Body, cx)
                        .child(format!("✅ {}", invite.sentence(now))),
                ),
                Some(Err(error)) => link.child(
                    div()
                        .id("groups-join-preview")
                        .role(gpui_kit::Role::Status)
                        .aria_label(error.advice())
                        .test_support()
                        .w_full()
                        .whitespace_normal()
                        .p(t.space.compact)
                        .sovra_surface(Surface::Subtle, cx)
                        .sovra_text(TextRole::Body, cx)
                        .text_color(cx.theme().danger)
                        .child(error.advice()),
                ),
            })
        };
        let reach = self.groups.network.reach;
        if matches!(reach, Reachability::Offline | Reachability::SameNetworkOnly) {
            join = join.child(
                h_flex()
                    .id("groups-join-reach")
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap(t.space.small)
                    .p(t.space.compact)
                    .sovra_surface(Surface::Subtle, cx)
                    .child(status_dot(cx.theme().warning, cx))
                    .child(
                        words(format!("{}. {}", reach.title(), reach.detail()), cx)
                            .flex_1()
                            .min_w_0(),
                    ),
            );
        }
        join.child(field(
            "groups-join-computer-name",
            "2. What do you call this computer?",
            &form.computer_name,
            "So the group can tell your computers apart, like Grandad's tablet.",
            cx,
        ))
        .child(
            h_flex()
                .flex_wrap()
                .gap(t.space.small)
                .items_center()
                .child(if by_code {
                    design::primary_button("groups-join-code-button", "Join the group", cx)
                        .disabled(joining)
                        .on_click(cx.listener(|view, _, _, cx| {
                            // The numbers work for one try: one press, one try.
                            if view.groups_form.starting.is_some() {
                                return;
                            }
                            let form = &view.groups_form;
                            let command = GroupCommand::JoinWithCode {
                                code: value(&form.join_code, cx),
                                computer_name: value(&form.computer_name, cx),
                            };
                            view.groups_form.starting = sent(command, cx).then_some(Starting::Join);
                            cx.notify();
                        }))
                } else {
                    design::primary_button("groups-join-button", "Join the group", cx)
                        .disabled(joining || link_is_bad)
                        .on_click(cx.listener(|view, _, _, cx| {
                            let form = &view.groups_form;
                            let command = GroupCommand::Join {
                                link: value(&form.join_link, cx),
                                computer_name: value(&form.computer_name, cx),
                            };
                            send(command, cx);
                        }))
                })
                .child(Self::back_to_choose(cx))
                .children(
                    (joining && waiting.is_none())
                        .then(|| caption("Connecting to the other computer…", cx)),
                ),
        )
        .children(waiting.map(|waiting| {
            // Far-away computers are often switched off: say so, keep trying, and
            // let the person stop.
            v_flex()
                .id("groups-join-waiting")
                .role(gpui_kit::Role::Status)
                .aria_label(waiting.message())
                .test_support()
                .w_full()
                .gap(t.space.small)
                .p(t.space.medium)
                .sovra_surface(Surface::Subtle, cx)
                .border_1()
                .border_color(cx.theme().primary)
                .child(heading("⏳ Still trying to reach them", cx))
                .child(words(waiting.message(), cx))
                .child(caption(
                    format!(
                        "Tried {} so far. Sovra tries again every few seconds.",
                        if waiting.tries == 1 {
                            "once".to_owned()
                        } else {
                            format!("{} times", waiting.tries)
                        }
                    ),
                    cx,
                ))
                .child(
                    h_flex().child(
                        design::button("groups-join-stop", "Stop trying", cx)
                            .small()
                            .accessibility_label("Stop trying to join the group")
                            .on_click(cx.listener(|_, _, _, cx| {
                                send(GroupCommand::CancelPairing, cx);
                            })),
                    ),
                )
        }))
        .child(words(
            "No invite yet? Ask the person who started the group to open Groups, choose Invite someone, and send you a link.",
            cx,
        ))
    }

    /// "Do these pictures match the other screen?" — both people answer before a
    /// computer joins by code.
    fn render_picture_check(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let PairingStage::ConfirmCode { code, here, .. } = &self.groups.pairing else {
            return None;
        };
        let t = design::tokens(cx);
        let pictures: String = code
            .emoji
            .iter()
            .map(|(picture, _)| *picture)
            .collect::<Vec<_>>()
            .join("  ");
        let mut check = v_flex()
            .id("groups-picture-check")
            .test_support()
            .w_full()
            .gap(t.space.small)
            .p(t.space.medium)
            .sovra_surface(Surface::Matte, cx)
            .child(
                div()
                    .sovra_text(TextRole::SectionTitle, cx)
                    .child("One last check"),
            )
            .child(words(
                "Look at both screens. Do they show the same four pictures and the same numbers? This makes sure you're joining the right computer.",
                cx,
            ))
            .child(
                div()
                    .id("groups-pictures")
                    .test_support()
                    .aria_label(code.spoken())
                    .sovra_text(TextRole::PageTitle, cx)
                    .child(pictures),
            )
            .child(caption(format!("{} · {}", code.spoken(), code.digits), cx));
        check = match here {
            None => check.child(
                h_flex()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        design::primary_button("groups-pictures-match", "Yes, they match", cx)
                            .on_click(cx.listener(|_, _, _, cx| {
                                send(GroupCommand::ConfirmCode { matches: true }, cx);
                            })),
                    )
                    .child(
                        design::button("groups-pictures-differ", "No, they're different", cx)
                            .on_click(cx.listener(|_, _, _, cx| {
                                send(GroupCommand::ConfirmCode { matches: false }, cx);
                            })),
                    ),
            ),
            Some(_) => check.child(caption("Waiting for the other person to check…", cx)),
        };
        Some(check)
    }

    /// Show which group will receive a share, including your role there.
    fn render_group_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let view = &self.groups;
        let Some(group) = view.group.as_ref() else {
            return v_flex().id("groups-header").into_any_element();
        };
        let computers: usize = group.people.values().map(|m| m.devices.len()).sum();
        let people = group.people.len();
        let identity = view
            .my_person()
            .and_then(|person| group.people.get(&person))
            .map(|member| format!("{} ({}) · ", member.name, role_name(member.role)))
            .unwrap_or_default();
        let summary = format!(
            "{identity}{people} {} · {computers} {}",
            if people == 1 { "person" } else { "people" },
            if computers == 1 {
                "computer"
            } else {
                "computers"
            },
        );
        v_flex()
            .id("groups-header")
            .role(gpui_kit::Role::Group)
            .aria_label(group.name.clone())
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(
                design::page_header(group.name.clone(), summary, cx)
                    .id("groups-page-title")
                    .test_support()
                    .aria_label(design::chrome(cx, ChromeKey::NavGroups)),
            )
            .child(self.render_switcher(cx))
            .child(self.render_connection(cx))
            .into_any_element()
    }

    /// How this computer is connected: whether it works from anywhere, who is
    /// online now, when it last caught up, and "Check now".
    fn render_connection(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let network = &self.groups.network;
        let now = Timestamp(now_millis());
        let summary = self.groups.connection_summary(now);
        let expanded = self.groups_form.is_open(Panel::Connection);
        let color = match network.reach {
            Reachability::Anywhere => cx.theme().success,
            Reachability::Connecting => t.text_secondary,
            Reachability::SameNetworkOnly => cx.theme().warning,
            Reachability::Offline => cx.theme().danger,
        };
        v_flex()
            .id("groups-connection")
            .role(gpui_kit::Role::Status)
            .aria_label(format!("{}. {summary}", network.reach.title()))
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .p(t.space.compact)
            .sovra_surface(Surface::Subtle, cx)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .gap(t.space.small)
                    .child(
                        h_flex()
                            .min_w_0()
                            .prefer_width(t.layout.content_min_width / 2.)
                            .gap(t.space.small)
                            .child(status_dot(color, cx))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        heading(network.reach.title(), cx)
                                            .id("groups-reach")
                                            .test_support(),
                                    )
                                    .child(
                                        words(summary, cx)
                                            .id("groups-connection-summary")
                                            .test_support(),
                                    ),
                            ),
                    )
                    .child(
                        design::button(
                            "groups-network-details",
                            if expanded {
                                "Hide details"
                            } else {
                                "Connection details"
                            },
                            cx,
                        )
                        .small()
                        .ghost()
                        .toggled(expanded)
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.groups_form.toggle(Panel::Connection);
                            cx.notify();
                        })),
                    )
                    .child(
                        design::button(
                            "groups-check-now",
                            if network.checking {
                                "Checking…"
                            } else {
                                "Check now"
                            },
                            cx,
                        )
                        .small()
                        .accessibility_label("Check for anything new from your group now")
                        .disabled(network.checking)
                        .on_click(cx.listener(|_, _, _, cx| {
                            send(GroupCommand::CheckNow, cx);
                        })),
                    ),
            )
            .children(
                (expanded
                    || matches!(
                        network.reach,
                        Reachability::Offline | Reachability::SameNetworkOnly
                    ))
                .then(|| {
                    words(
                        format!("{} {}", network.reach.detail(), network.checked_label(now)),
                        cx,
                    )
                }),
            )
            .children(expanded.then(|| {
                h_flex().child(
                    design::button(
                        "groups-relay-toggle",
                        if self.groups_form.is_open(Panel::Relay) {
                            "Hide relay settings"
                        } else {
                            "Relay settings…"
                        },
                        cx,
                    )
                    .small()
                    .ghost()
                    .accessibility_label("Show or hide which relay this computer uses")
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.groups_form.toggle(Panel::Relay);
                        cx.notify();
                    })),
                )
            }))
            .children(
                (expanded && self.groups_form.is_open(Panel::Relay)).then(|| self.render_relay(cx)),
            )
            .into_any_element()
    }

    /// "Use my own relay": which relay this computer uses, and the one place to
    /// change it. Most people never need to.
    fn render_relay(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let current = self.groups.relay.as_ref();
        let mut panel = v_flex()
            .id("groups-relay")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .p(t.space.compact)
            .sovra_surface(Surface::Matte, cx)
            .child(
                words(relay_summary(current.map(String::as_str)), cx)
                    .id("groups-relay-now")
                    .role(gpui_kit::Role::Status)
                    .aria_label(relay_summary(current.map(String::as_str)))
                    .test_support(),
            )
            .child(words(
                "A relay helps your group's computers reach each other when they're on different networks. It passes messages along still locked, so it can't read them. Most people never need to change this.",
                cx,
            ));
        if self.groups.network.reach == Reachability::SameNetworkOnly {
            return panel
                .child(words(
                    "This computer was started in same-network mode, so it doesn't use a relay at all.",
                    cx,
                ))
                .into_any_element();
        }
        let typed = value(&self.groups_form.relay, cx);
        let checked = check_relay(&typed);
        let ready = matches!(&checked, Ok(Some(relay)) if Some(relay) != current);
        panel = panel.child(field(
            "groups-relay-input",
            "Use my own relay",
            &self.groups_form.relay,
            "If you or your workplace run a Sovra relay, paste its address here. Everyone in the group keeps working, whichever relay each computer uses.",
            cx,
        ));
        if let Err(problem) = &checked {
            let problem = problem.to_string();
            panel = panel.child(
                caption(problem.clone(), cx)
                    .id("groups-relay-problem")
                    .role(gpui_kit::Role::Status)
                    .aria_label(problem)
                    .test_support()
                    .w_full()
                    .whitespace_normal()
                    .text_color(cx.theme().danger),
            );
        }
        let mut buttons = h_flex().flex_wrap().gap(t.space.small).child(
            design::primary_button("groups-relay-save", "Use this relay", cx)
                .small()
                .accessibility_label("Use the relay address typed above")
                .disabled(!ready)
                .on_click(cx.listener(|view, _, _, cx| {
                    let relay = value(&view.groups_form.relay, cx);
                    if matches!(check_relay(&relay), Ok(Some(_))) {
                        // The address stays typed until this computer has kept it.
                        let command = GroupCommand::SetRelay {
                            relay: relay.clone(),
                        };
                        view.groups_form.relay_sent = sent(command, cx).then_some(relay);
                    }
                    cx.notify();
                })),
        );
        if current.is_some() {
            buttons = buttons.child(
                design::button("groups-relay-default", "Use the standard relays again", cx)
                    .small()
                    .accessibility_label("Stop using your own relay and use the standard ones")
                    .on_click(cx.listener(|_, _, _, cx| {
                        send(
                            GroupCommand::SetRelay {
                                relay: String::new(),
                            },
                            cx,
                        );
                    })),
            );
        }
        panel.child(buttons).into_any_element()
    }

    /// "Getting started": what this new group still has to do, each with a button.
    fn render_first_steps(
        steps: Vec<sovra_core::group::FirstStep>,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        if steps.is_empty() {
            return None;
        }
        let t = design::tokens(cx);
        let mut list = v_flex()
            .id("groups-first-steps")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .p(t.space.medium)
            .sovra_surface(Surface::Matte, cx)
            .child(
                div()
                    .sovra_text(TextRole::SectionTitle, cx)
                    .child("Getting started"),
            );
        for (index, step) in steps.into_iter().enumerate() {
            let mut row = h_flex()
                .id(("groups-step", index))
                .test_support()
                .aria_label(format!(
                    "{}: {}",
                    step.title,
                    if step.done { "done" } else { "to do" }
                ))
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap(t.space.small)
                .child(
                    div()
                        .flex_shrink_0()
                        .child(if step.done { "✅" } else { "⬜" }),
                )
                .child(heading(step.title, cx).flex_1().min_w_0());
            if let Some(page) = step.page {
                row = row.child(
                    design::button(("groups-step-do", index), page.title(), cx)
                        .small()
                        .accessibility_label(format!(
                            "Open {} to {}",
                            page.title(),
                            step.title.to_lowercase()
                        ))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.open_group_page(page, cx);
                        })),
                );
            }
            list = list.child(row);
        }
        Some(list)
    }

    /// One button per page inside the group; the open one is selected.
    fn render_page_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let current = self.current_page();
        // The rarely used pages stay behind "More" unless one of them is open.
        let more = self.groups_form.is_open(Panel::MorePages) || !current.is_everyday();
        v_flex()
            .w_full()
            .gap(t.space.compact)
            .child(
                h_flex()
                    .id("groups-pages")
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.small)
                    .children(
                        GroupPage::ALL
                            .into_iter()
                            .filter(|page| more || page.is_everyday())
                            .map(|page| {
                                design::button(
                                    SharedString::from(format!("groups-page-{}", page.id())),
                                    page.title(),
                                    cx,
                                )
                                .small()
                                .selected(page == current)
                                .toggled(page == current)
                                .accessibility_label(format!("Open {}", page.title()))
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.open_group_page(page, cx);
                                }))
                            }),
                    )
                    .children((current.is_everyday()).then(|| {
                        design::button(
                            "groups-more-pages",
                            if more { "Fewer choices" } else { "More…" },
                            cx,
                        )
                        .small()
                        .ghost()
                        .accessibility_label(if more {
                            "Show fewer choices"
                        } else {
                            "Show more choices: shared helpers, borrow an AI, smaller circles and history"
                        })
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.groups_form.toggle(Panel::MorePages);
                            cx.notify();
                        }))
                    })),
            )
    }

    /// The open page: what it's for, how to use it, then its controls.
    fn render_group_page(
        &self,
        page: GroupPage,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let content = match page {
            GroupPage::People => self.render_people(cx).into_any_element(),
            GroupPage::Invite => self.render_invites(cx).into_any_element(),
            GroupPage::Notes => self.render_knowledge(cx).into_any_element(),
            GroupPage::Helpers => self.render_templates(cx).into_any_element(),
            GroupPage::Ask => self.render_federated(cx).into_any_element(),
            GroupPage::BorrowAi => self.render_work(cx).into_any_element(),
            GroupPage::Departments => self.render_departments(cx).into_any_element(),
            GroupPage::History => self.render_audit(cx).into_any_element(),
        };
        let result_showing = page == GroupPage::Invite
            && (self.groups.invite.is_some() || self.groups.short_code.is_some());
        let steps_open = self.groups_form.is_open(Panel::HowTo);
        let (description, steps): (&str, &[&str]) = match page {
            GroupPage::Notes if !self.groups.can_add() => (
                "Read notes people have shared with you.",
                &[
                    "Look below for notes and who shared them.",
                    "To add notes, ask an admin to change your role on People.",
                ],
            ),
            GroupPage::Invite if !self.groups.can_manage() => (
                "Add another computer of your own.",
                &[
                    "Choose a link or six numbers below.",
                    "On your other computer, open Groups and choose Join a group.",
                ],
            ),
            GroupPage::Departments if !self.groups.can_manage() => (
                page.what(),
                &[
                    "Look below for the people in each circle.",
                    "Ask an admin to add a circle or change who belongs.",
                ],
            ),
            _ => (page.what(), page.how()),
        };
        v_flex()
            .id(SharedString::from(format!("groups-pane-{}", page.id())))
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .p(t.space.medium)
            .sovra_surface(Surface::Matte, cx)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        div()
                            .sovra_text(TextRole::SectionTitle, cx)
                            .child(page.title()),
                    )
                    .children((!result_showing).then(|| {
                        design::button(
                            "groups-how-toggle",
                            if steps_open {
                                "Hide steps"
                            } else {
                                "Show steps"
                            },
                            cx,
                        )
                        .small()
                        .ghost()
                        .toggled(steps_open)
                        .accessibility_label(format!(
                            "{} steps for {}",
                            if steps_open { "Hide" } else { "Show" },
                            page.title()
                        ))
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.groups_form.toggle(Panel::HowTo);
                            cx.notify();
                        }))
                    })),
            )
            .children((!result_showing).then(|| words(description, cx)))
            // A fresh link or code carries its own steps and must not sit below
            // the general ones.
            .children((!result_showing && steps_open).then(|| {
                v_flex()
                    .w_full()
                    .gap(t.space.compact)
                    .p(t.space.compact)
                    .sovra_surface(Surface::Subtle, cx)
                    .child(heading("How to use it", cx))
                    .child(numbered("groups-pane-how", steps, cx))
            }))
            .child(content)
    }

    fn render_people(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let mut people = v_flex().w_full().min_w_0().gap(t.space.medium);
        if self.groups.show_second_admin_banner() {
            let alone = self
                .groups
                .group
                .as_ref()
                .is_some_and(|group| group.people.len() < 2);
            people = people.child(
                words(
                    if alone {
                        "Tip: once someone else has joined, choose Admin under their name. A second admin can still look after the group, and let invited people in, if this computer is lost, broken or switched off."
                    } else {
                        "Tip: make someone else an admin too, so the group can still be looked after if this computer is lost or broken, and invited people can join while it's off. Choose Admin under their name."
                    },
                    cx,
                )
                .id("groups-second-admin")
                .p(t.space.compact)
                .sovra_surface(Surface::Subtle, cx),
            );
        }
        let leave = if self.groups_form.confirm_leave {
            v_flex()
                .id("groups-leave-confirm")
                .test_support()
                .w_full()
                .gap(t.space.small)
                .p(t.space.compact)
                .sovra_surface(Surface::Subtle, cx)
                .child(words(
                    format!(
                        "Leave {} on all your computers? Shared group items will no longer appear here. Copies you saved separately stay. If you are the only person, this ends the group; otherwise you can join again with a new invite.",
                        self.groups
                            .group
                            .as_ref()
                            .map_or_else(|| "the group".to_owned(), |group| format!("“{}”", group.name)),
                    ),
                    cx,
                ))
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap(t.space.small)
                        .child(
                            design::button("groups-leave", "Yes, leave the group", cx)
                                .small()
                                .accessibility_label("Yes, leave this group on all your computers")
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.groups_form.confirm_leave = false;
                                    send(GroupCommand::Leave, cx);
                                })),
                        )
                        .child(
                            design::button("groups-leave-cancel", "No, stay", cx)
                                .small()
                                .ghost()
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.groups_form.confirm_leave = false;
                                    cx.notify();
                                })),
                        ),
                )
                .into_any_element()
        } else {
            v_flex()
                .id("groups-leave-row")
                .child(
                    h_flex().child(
                        design::button("groups-leave-ask", "Leave this group", cx)
                            .small()
                            .accessibility_label("Leave this group on all your computers")
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.groups_form.confirm_leave = true;
                                cx.notify();
                            })),
                    ),
                )
                .into_any_element()
        };
        people.child(self.render_roster(cx)).child(leave)
    }

    fn render_roster(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let manage = self.groups.can_manage();
        let confirm = self.groups_form.confirm_remove.clone();
        let everyone = self.groups.group.as_ref().map_or(0, |g| g.people.len());
        // A large group gets a box to find one person; a family does not need it.
        let finding = everyone > FIND_PEOPLE_FROM;
        let wanted = if finding {
            value(&self.groups_form.find_person, cx)
        } else {
            String::new()
        };
        let found = self.groups.people_matching(&wanted);
        // A big group comes a page at a time, like its notes.
        let on_page = self.groups_form.people_shown.max(PEOPLE_PAGE);
        let more = (found.len() > on_page).then(|| {
            h_flex().child(
                design::button(
                    "groups-people-more",
                    format!("Show {} more", (found.len() - on_page).min(PEOPLE_PAGE)),
                    cx,
                )
                .small()
                .accessibility_label("Show more people")
                .on_click(cx.listener(|view, _, _, cx| {
                    view.groups_form.people_shown =
                        view.groups_form.people_shown.max(PEOPLE_PAGE) + PEOPLE_PAGE;
                    cx.notify();
                })),
            )
        });
        v_flex()
            .id("groups-roster")
            .test_support()
            .w_full()
            .gap(t.space.compact)
            .children(finding.then(|| {
                field(
                    "groups-find-person",
                    "Find a person",
                    &self.groups_form.find_person,
                    "Type part of their name or of their computer's name.",
                    cx,
                )
            }))
            .children((finding && !wanted.is_empty()).then(|| {
                let count = match found.len() {
                    0 => format!("Nobody in this group matches “{wanted}”."),
                    1 => format!("1 of {everyone} people"),
                    n => format!("{n} of {everyone} people"),
                };
                caption(count.clone(), cx)
                    .id("groups-find-person-count")
                    .role(gpui_kit::Role::Status)
                    .aria_label(count)
                    .test_support()
            }))
            .children(found.into_iter().take(on_page).map(|(index, row)| {
                let person = row.person;
                let person_key = format!("person:{}", person.to_hex());
                let mine = row
                    .computers
                    .iter()
                    .any(|computer| computer.is_this_computer);
                let person_name = if mine {
                    format!("{} (you)", row.name)
                } else {
                    row.name.clone()
                };
                let person_spoken = format!("{person_name} · {}", row.role_label);
                let mut card = v_flex()
                    .id(("groups-person", index))
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.compact)
                    .p(t.space.compact)
                    .sovra_surface(Surface::Subtle, cx)
                    .child(
                        h_flex()
                            .id(("groups-person-header", index))
                            .test_support()
                            .role(gpui_kit::Role::Note)
                            .aria_label(person_spoken)
                            .flex_wrap()
                            .items_center()
                            .gap(t.space.small)
                            .child(heading(person_name, cx))
                            .child(caption(row.role_label, cx)),
                    );
                for (slot, computer) in row.computers.iter().enumerate() {
                    let device = computer.device;
                    let key = format!("computer:{}", device.to_hex());
                    let now = Timestamp(now_millis());
                    let label = if computer.is_this_computer {
                        format!("💻 {} (this computer)", computer.name)
                    } else {
                        format!("💻 {} · {}", computer.name, computer.status(now))
                    };
                    let online = computer.is_this_computer || computer.is_online(now);
                    let name = computer.name.clone();
                    let mut line = h_flex()
                        .id(("groups-computer", index * 100 + slot))
                        .aria_label(label.clone())
                        .test_support()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .items_center()
                        .gap(t.space.small)
                        .child(status_dot(
                            if online {
                                cx.theme().success
                            } else {
                                t.text_secondary
                            },
                            cx,
                        ))
                        .child(caption(label, cx).flex_1().min_w_0().whitespace_normal());
                    if (manage || mine) && !computer.is_this_computer {
                        if confirm.as_deref() == Some(key.as_str()) {
                            let warning = removal_warning(&name);
                            line = line
                                .child(
                                    caption(warning.clone(), cx)
                                        .id(("groups-remove-computer-warning", index * 100 + slot))
                                        .test_support()
                                        .role(gpui_kit::Role::Alert)
                                        .aria_label(warning)
                                        .whitespace_normal(),
                                )
                                .child(
                                    design::button(
                                        ("groups-remove-computer-yes", index * 100 + slot),
                                        "Yes, remove",
                                        cx,
                                    )
                                    .small()
                                    .on_click(cx.listener(
                                        move |view, _, _, cx| {
                                            view.groups_form.confirm_remove = None;
                                            send(GroupCommand::RemoveComputer { device }, cx);
                                        },
                                    )),
                                );
                        } else {
                            line = line.child(
                                design::button(
                                    ("groups-remove-computer", index * 100 + slot),
                                    "Remove",
                                    cx,
                                )
                                .ghost()
                                .xsmall()
                                .accessibility_label(format!("Remove {name} from the group"))
                                .on_click(cx.listener(
                                    move |view, _, _, cx| {
                                        view.groups_form.confirm_remove = Some(key.clone());
                                        cx.notify();
                                    },
                                )),
                            );
                        }
                    }
                    card = card.child(line);
                }
                if manage && !mine {
                    let name = row.name.clone();
                    card = card
                        .child(role_picker(
                            ("groups-role", index),
                            &format!("What can {name} do?"),
                            row.role,
                            cx,
                            move |role, _, cx| {
                                send(GroupCommand::ChangeRole { person, role }, cx);
                            },
                        ))
                        .child(h_flex().flex_wrap().gap(t.space.small).child(
                            if confirm.as_deref() == Some(person_key.as_str()) {
                                design::button(
                                    ("groups-remove-person-yes", index),
                                    "Yes, remove them",
                                    cx,
                                )
                                .small()
                                .on_click(cx.listener(
                                    move |view, _, _, cx| {
                                        view.groups_form.confirm_remove = None;
                                        send(GroupCommand::RemovePerson { person }, cx);
                                    },
                                ))
                            } else {
                                design::button(
                                    ("groups-remove-person", index),
                                    "Remove from group",
                                    cx,
                                )
                                .ghost()
                                .xsmall()
                                .on_click(cx.listener(
                                    move |view, _, _, cx| {
                                        view.groups_form.confirm_remove = Some(person_key.clone());
                                        cx.notify();
                                    },
                                ))
                            },
                        ));
                }
                card
            }))
            .children(more)
    }

    fn render_invites(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let manage = self.groups.can_manage();
        let more = self.groups_form.is_open(Panel::MoreInvite) || !manage;
        let mut invites = v_flex()
            .id("groups-invites")
            .test_support()
            .w_full()
            .gap(t.space.medium);
        // What the person just asked for goes first, so it is never below the fold.
        if self.groups_form.copy_pending {
            invites = invites.child(caption("Making your invite link…", cx));
        }
        if let Some((code, expires_at)) = self.groups.short_code.clone() {
            let now = Timestamp(now_millis());
            let time_note = if expires_at.millis() <= now.millis() {
                "These numbers have run out. Press the button again for new ones.".to_owned()
            } else {
                format!(
                    "Both computers need to be on the same Wi-Fi. The numbers work for one try, for {}.",
                    time_left_label(expires_at, now)
                )
            };
            invites = invites.child(
                v_flex()
                    .id("groups-short-code-card")
                    .test_support()
                    .w_full()
                    .gap(t.space.small)
                    .p(t.space.medium)
                    .sovra_surface(Surface::Subtle, cx)
                    .border_1()
                    .border_color(cx.theme().primary)
                    .child(heading("🔢 Your six numbers", cx))
                    .child(
                        div()
                            .id("groups-short-code")
                            .test_support()
                            .aria_label(code.clone())
                            .sovra_text(TextRole::PageTitle, cx)
                            .child(code),
                    )
                    .child(numbered(
                        "groups-short-code-steps",
                        &[
                            "On the other computer, open Groups and choose Join a group.",
                            "Choose We're in the same room, and type these six numbers.",
                            "Both screens then show four pictures. If they match, press Yes, they match on both.",
                        ],
                        cx,
                    ))
                    .child(
                        words(time_note.clone(), cx)
                            .id("groups-short-code-time")
                            .role(gpui_kit::Role::Status)
                            .aria_label(time_note)
                            .test_support(),
                    ),
            );
        }
        if let Some((link, expires_at)) = self.groups.invite.clone() {
            let mono = cx.theme().mono_font_family.clone();
            let remaining = (expires_at.millis() - now_millis()).max(0);
            let left = time_left_label(expires_at, Timestamp(now_millis()));
            let mut card = v_flex()
                .id("groups-invite-card")
                .test_support()
                .w_full()
                .min_w_0()
                .gap(t.space.small)
                .p(t.space.medium)
                .sovra_surface(Surface::Subtle, cx)
                .border_1()
                .border_color(cx.theme().primary)
                .child(heading("✉️ Your invite link is ready", cx));
            if self.groups_form.copied_link.as_ref() == Some(&link) {
                card = card.child(words(
                    "✅ Copied! Now paste it into an email or message to them.",
                    cx,
                ));
            }
            card = card
                .child(numbered(
                    "groups-invite-steps",
                    &[
                        "Paste the link into an email or a message and send it. (Right-click and choose Paste, or press Ctrl and V.) They can be anywhere: the link works over the internet.",
                        "They need Sovra on their computer. Then they open Groups, choose Join a group, and paste the link.",
                        "Have Sovra open on this computer when they join. If it's off, another admin's computer that is on can let them in. Otherwise theirs keeps trying and joins as soon as one of you is back.",
                    ],
                    cx,
                ))
                .child(words(
                    format!("The link works once, for {left} more. You can cancel it below at any time."),
                    cx,
                ))
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .gap(t.space.small)
                        .child(
                            div()
                                .id("groups-invite-link")
                                .test_support()
                                .role(gpui_kit::Role::Note)
                                .aria_label(format!("Invite link: {link}"))
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_family(mono)
                                .sovra_text(TextRole::Caption, cx)
                                .child(link.clone()),
                        )
                        .child(
                            design::button("groups-copy-link", "Copy the link again", cx)
                                .small()
                                .accessibility_label("Copy group invite link")
                                .disabled(remaining == 0 || self.groups_form.copy_pending)
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(link.clone()));
                                    view.groups_form.copied_link = Some(link.clone());
                                    cx.notify();
                                })),
                        ),
                );
            if !self.groups.invite_qr.is_empty() {
                card = card
                    .child(words(
                        "Or, if they're next to you, they can point their phone or tablet camera at this square.",
                        cx,
                    ))
                    .child(h_flex().child(crate::connections_view::scan_code(
                        "groups-invite-qr",
                        self.groups.invite_qr.clone(),
                        cx,
                    )));
            }
            invites = invites.child(card);
        }
        if !self.groups.pending_invites.is_empty() {
            invites = invites.child(self.render_pending_invites(cx));
        }
        if manage {
            invites = invites.child(
                v_flex()
                    .w_full()
                    .gap(t.space.small)
                    .p(t.space.compact)
                    .sovra_surface(Surface::Subtle, cx)
                    .child(field(
                        "groups-invite-name",
                        "What's their name?",
                        &self.groups_form.invite_name,
                        "This is how they'll appear in your group.",
                        cx,
                    ))
                    .child(role_picker(
                        ("groups-invite-role", 0),
                        "What can they do?",
                        self.groups_form.invite_role,
                        cx,
                        |role, view, _| view.groups_form.invite_role = role,
                    ))
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap(t.space.small)
                            .child(
                                design::primary_button(
                                    "groups-invite-member",
                                    "Create invite link",
                                    cx,
                                )
                                .accessibility_label("Create and copy an invite link")
                                .disabled(self.groups_form.copy_pending)
                                .on_click(cx.listener(|view, _, _, cx| {
                                    let name = value(&view.groups_form.invite_name, cx);
                                    let role = view.groups_form.invite_role;
                                    view.create_and_copy_invite(
                                        GroupCommand::InvitePerson { name, role },
                                        cx,
                                    );
                                })),
                            )
                            .child(
                                design::button(
                                    "groups-code-person",
                                    "They're sitting next to me",
                                    cx,
                                )
                                .accessibility_label(
                                    "They're sitting next to me: show six numbers to type on their computer",
                                )
                                .on_click(cx.listener(|view, _, _, cx| {
                                    let name = value(&view.groups_form.invite_name, cx);
                                    let role = view.groups_form.invite_role;
                                    send(
                                        GroupCommand::ShowShortCode {
                                            kind: InviteKind::Person { name, role },
                                        },
                                        cx,
                                    );
                                })),
                            ),
                    )
                    .child(
                        div()
                            .id("groups-invite-warning")
                            .test_support()
                            .w_full()
                            .whitespace_normal()
                            .sovra_text(TextRole::Body, cx)
                            .child("Send the link privately. Anyone with it can join. It works once and expires after 7 days."),
                    ),
            );
            invites = invites.child(
                h_flex().child(
                    design::button(
                        "groups-more-invite",
                        if more {
                            "Fewer ways to invite"
                        } else {
                            "More ways to invite…"
                        },
                        cx,
                    )
                    .small()
                    .ghost()
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.groups_form.toggle(Panel::MoreInvite);
                        cx.notify();
                    })),
                ),
            );
        } else {
            invites = invites.child(words(
                "Only an admin (someone in charge of the group) can invite new people. Ask them to send an invite. You can still add your own computers below.",
                cx,
            ));
        }
        if !more {
            return invites;
        }
        invites.child(
            v_flex()
                .w_full()
                .gap(t.space.small)
                .p(t.space.compact)
                .sovra_surface(Surface::Subtle, cx)
                .child(heading("Add another of my own computers", cx))
                .child(words(
                    "Use this for your second laptop, desktop or tablet. It joins as you, not as a new person.",
                    cx,
                ))
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap(t.space.small)
                        .child(
                            design::button(
                                "groups-invite-computer",
                                "Create a link for my other computer",
                                cx,
                            )
                            .small()
                            .disabled(self.groups_form.copy_pending)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.create_and_copy_invite(GroupCommand::InviteComputer, cx);
                            })),
                        )
                        .child(
                            design::button(
                                "groups-code-computer",
                                "Show six numbers for my other computer",
                                cx,
                            )
                            .small()
                            .on_click(cx.listener(|_, _, _, cx| {
                                send(
                                    GroupCommand::ShowShortCode {
                                        kind: InviteKind::OwnDevice,
                                    },
                                    cx,
                                );
                            })),
                        ),
                ),
        )
    }

    /// Invites nobody has used yet: who each is for, how long it still works,
    /// its link again, and a way to stop it.
    fn render_pending_invites(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let now = Timestamp(now_millis());
        v_flex()
            .id("groups-pending-invites")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .p(t.space.compact)
            .sovra_surface(Surface::Subtle, cx)
            .child(heading("Invites waiting to be used", cx))
            .child(words(
                "These links still work. Each one lets one computer in, then stops.",
                cx,
            ))
            .children(
                self.groups
                    .pending_invites
                    .iter()
                    .enumerate()
                    .map(|(index, invite)| {
                        let id = invite.id;
                        let who = invite.who();
                        let line = format!(
                            "{who} · works for {} more",
                            time_left_label(invite.expires_at, now)
                        );
                        h_flex()
                            .id(("groups-pending-invite", index))
                            .aria_label(line.clone())
                            .test_support()
                            .w_full()
                            .min_w_0()
                            .flex_wrap()
                            .items_center()
                            .gap(t.space.small)
                            .child(
                                caption(format!("✉️ {line}"), cx)
                                    .flex_1()
                                    .min_w_0()
                                    .whitespace_normal(),
                            )
                            .child(
                                design::button(
                                    ("groups-pending-invite-show", index),
                                    "Copy link again",
                                    cx,
                                )
                                .small()
                                .accessibility_label(format!(
                                    "Copy the invite link for {who} again"
                                ))
                                .disabled(self.groups_form.copy_pending)
                                .on_click(cx.listener(
                                    move |view, _, _, cx| {
                                        view.create_and_copy_invite(
                                            GroupCommand::ShowInvite { id },
                                            cx,
                                        );
                                    },
                                )),
                            )
                            .child(
                                design::button(
                                    ("groups-pending-invite-cancel", index),
                                    "Cancel invite",
                                    cx,
                                )
                                .small()
                                .ghost()
                                .accessibility_label(format!("Cancel the invite for {who}"))
                                .on_click(cx.listener(
                                    move |_, _, _, cx| {
                                        send(GroupCommand::CancelInvite { id }, cx);
                                    },
                                )),
                            )
                    }),
            )
    }

    fn note_draft(&self, cx: &Context<Self>) -> NoteDraft {
        use sovra_core::group::Space;
        let space = match (
            self.groups_form.share_department,
            self.groups_form.share_with,
        ) {
            (Some(id), _) => Space::Department { id },
            (None, Some(person)) => self
                .groups
                .my_person()
                .map_or(Space::Group, |me| Space::pair(me, person)),
            (None, None) => Space::Group,
        };
        NoteDraft {
            text: value(&self.groups_form.share, cx),
            space,
        }
    }

    fn render_knowledge(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let me = self.groups.this_computer;
        let manage = self.groups.can_manage();
        let my_person = me.and_then(|device| {
            self.groups
                .group
                .as_ref()
                .and_then(|group| group.owner_of(&device))
                .map(|member| member.person)
        });
        let can_add = self.groups.can_add();
        let confirm = self.groups_form.confirm_remove.clone();
        let correcting = self.groups_form.correcting;
        let correction_sent = self.groups_form.correction_sent;
        let correction_text = value(&self.groups_form.correction, cx);
        let artifacts = self
            .groups
            .artifacts
            .iter()
            .filter(|artifact| artifact.is_latest())
            .count();
        let mut section = v_flex()
            .id("groups-knowledge")
            .test_support()
            .w_full()
            .gap(t.space.medium);
        if let Some(notice) = self.groups.role_notice() {
            section = section.child(
                words(notice, cx)
                    .id("groups-role-notice")
                    .role(gpui_kit::Role::Status)
                    .aria_label(notice)
                    .test_support()
                    .p(t.space.compact)
                    .sovra_surface(Surface::Subtle, cx),
            );
        }
        if can_add {
            let draft = self.note_draft(cx);
            let sharing = self.groups_form.pending_note.is_some();
            let already_shared = self.groups_form.shared_note.as_ref() == Some(&draft);
            let validation = check_share(&draft.text, &[]);
            let status = if sharing {
                "Sharing… Your words stay here until the note is saved."
            } else if already_shared {
                "Shared. Other computers receive it when they connect."
            } else if self.groups_form.shared_note.is_some() {
                "You changed the words or who can see them. Press Share to send a new note."
            } else {
                "Your note stays here if sharing fails."
            };
            let chosen = self.groups_form.share_with;
            let chosen_department = self.groups_form.share_department;
            let mut audience = h_flex()
                .id("groups-share-with")
                .flex_wrap()
                .gap(t.space.small)
                .child(
                    design::button("groups-share-everyone", "Everyone", cx)
                        .small()
                        .selected(chosen.is_none() && chosen_department.is_none())
                        .toggled(chosen.is_none() && chosen_department.is_none())
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.groups_form.share_with = None;
                            view.groups_form.share_department = None;
                            cx.notify();
                        })),
                );
            // A big group offers a few names, and the chosen one, until asked for all.
            let others = self.groups.others();
            let everyone = others.len();
            let all = self.groups_form.whole_lists.contains(&Picker::Audience)
                || everyone <= PICKER_NAMES;
            for (index, (person, name)) in others.into_iter().enumerate() {
                if !all && index >= PICKER_NAMES && chosen != Some(person) {
                    continue;
                }
                audience = audience.child(
                    design::button(("groups-share-just", index), format!("Just {name}"), cx)
                        .small()
                        .selected(chosen_department.is_none() && chosen == Some(person))
                        .toggled(chosen_department.is_none() && chosen == Some(person))
                        .accessibility_label(format!("Share only with {name}"))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.groups_form.share_with = Some(person);
                            view.groups_form.share_department = None;
                            cx.notify();
                        })),
                );
            }
            if !all {
                audience = audience.child(
                    design::button(
                        "groups-share-all-people",
                        format!("Show all {everyone} people"),
                        cx,
                    )
                    .small()
                    .ghost()
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.groups_form.whole_lists.insert(Picker::Audience);
                        cx.notify();
                    })),
                );
            }
            for (index, (department, name)) in self.groups.my_departments().into_iter().enumerate()
            {
                audience = audience.child(
                    design::button(
                        ("groups-share-department", index),
                        format!("Just {name}"),
                        cx,
                    )
                    .small()
                    .selected(chosen_department == Some(department))
                    .toggled(chosen_department == Some(department))
                    .accessibility_label(format!("Share only with the {name} circle"))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.groups_form.share_department = Some(department);
                        view.groups_form.share_with = None;
                        cx.notify();
                    })),
                );
            }
            section = section.child(
                v_flex()
                    .w_full()
                    .gap(t.space.small)
                    .p(t.space.compact)
                    .sovra_surface(Surface::Subtle, cx)
                    .child(heading("Share a note", cx))
                    .child(
                        Input::new(&self.groups_form.share)
                            .id("groups-share-input")
                            .aria_label("What do you want to share with your group?"),
                    )
                    .children(draft_examples(&self.groups_form.share, [
                        ("groups-note-meeting", "Meeting", "Our next meeting is on Friday at 10 am."),
                        ("groups-note-list", "Shopping list", "Please pick up "),
                    ], cx))
                    .child(caption("Who should see it?", cx))
                    .child(audience)
                    .child(
                        div().id("groups-share-status").role(gpui_kit::Role::Status)
                            .aria_label(status).test_support().child(caption(status, cx)),
                    )
                    .when(!draft.text.is_empty() && validation.is_err(), |form| {
                        form.child(caption("Keep a note to 2,000 characters. Share longer writing from Artifacts.", cx))
                    })
                    .child(h_flex().flex_wrap().gap(t.space.small)
                        .child(design::primary_button("groups-share", if sharing { "Sharing…" } else { "Share" }, cx)
                            .disabled(sharing || already_shared || validation.is_err())
                            .on_click(cx.listener(|view, _, _, cx| {
                                let draft = view.note_draft(cx);
                                if view.groups_form.pending_note.is_some()
                                    || view.groups_form.shared_note.as_ref() == Some(&draft)
                                    || check_share(&draft.text, &[]).is_err() { return; }
                                let command = match view.groups_form.share_department {
                                    Some(department) => GroupCommand::ShareInDepartment { department, text: draft.text.clone(), about: Vec::new() },
                                    None => GroupCommand::Share { text: draft.text.clone(), about: Vec::new(), with: view.groups_form.share_with },
                                };
                                match cx.global::<RuntimeClient>().0.send(Command::Group(command)) {
                                    Ok(()) => {
                                        view.groups_form.pending_note = Some((draft, view.groups.knowledge.iter().map(|detail| detail.id).collect()));
                                        view.groups.problem = None;
                                    }
                                    Err(_) => view.groups.problem = Some(sovra_core::group::GroupProblem::Other("Sharing isn't available right now. Your note is still here; try again.".into())),
                                }
                                cx.notify();
                            })))
                        .when(already_shared && !sharing, |row| row.child(
                            design::button("groups-new-note", "Write another note", cx)
                                .on_click(cx.listener(|view, _, window, cx| {
                                    // Only the confirmed, unchanged note can be cleared this way.
                                    if view.groups_form.shared_note.as_ref() == Some(&view.note_draft(cx)) {
                                        view.groups_form.share.update(cx, |input, cx| input.set_value("", window, cx));
                                        view.groups_form.shared_note = None;
                                        cx.notify();
                                    }
                                }))
                        )))
            );
        }
        section = section.child(
            div()
                .id("groups-shared-artifacts")
                .test_support()
                .child(words(
                    match artifacts {
                        0 => "Want to share a document, list or picture? Open it on the Artifacts page and press Share with my group.".to_owned(),
                        1 => "1 document, list or picture is shared with the group. You'll find it on the Artifacts page.".to_owned(),
                        n => format!("{n} documents, lists and pictures are shared with the group. You'll find them on the Artifacts page."),
                    },
                    cx,
                )),
        );
        section = section.child(heading("Notes shared so far", cx));
        if self.groups.knowledge.is_empty() {
            section = section.child(words(
                if can_add {
                    "No notes yet. Write one above and choose who can see it."
                } else {
                    "No notes yet. Notes people share with you will appear here."
                },
                cx,
            ));
        }
        // Many notes get a search box, and the page shows them a page at a time.
        let all = self.groups.knowledge.len();
        let searching = all > FIND_NOTES_FROM;
        let wanted = if searching {
            value(&self.groups_form.find_note, cx)
        } else {
            String::new()
        };
        let matching = self.groups.notes_matching(&wanted);
        let found = matching.len();
        let on_page = self.groups_form.notes_shown.max(NOTES_PAGE);
        if searching {
            section = section.child(field(
                "groups-find-note",
                "Search the notes",
                &self.groups_form.find_note,
                "Type a word from the note, or the name of who shared it.",
                cx,
            ));
            if !wanted.is_empty() {
                let count = match found {
                    0 => format!("No note matches “{wanted}”."),
                    1 => format!("1 of {all} notes"),
                    n => format!("{n} of {all} notes"),
                };
                section = section.child(
                    caption(count.clone(), cx)
                        .id("groups-find-note-count")
                        .role(gpui_kit::Role::Status)
                        .aria_label(count)
                        .test_support(),
                );
            }
        }
        let more = (found > on_page).then(|| {
            h_flex().child(
                design::button(
                    "groups-notes-more",
                    format!("Show {} more", (found - on_page).min(NOTES_PAGE)),
                    cx,
                )
                .small()
                .accessibility_label("Show more notes")
                .on_click(cx.listener(|view, _, _, cx| {
                    view.groups_form.notes_shown =
                        view.groups_form.notes_shown.max(NOTES_PAGE) + NOTES_PAGE;
                    cx.notify();
                })),
            )
        });
        section
            .children(matching.into_iter().take(on_page).map(|index| {
                let detail = &self.groups.knowledge[index];
                let id = detail.id;
                let erase_key = format!("erase:{id:?}");
                let mine = detail.person.is_some() && detail.person == my_person;
                let detail_text = if detail.text.is_empty() {
                    "(erased)".to_owned()
                } else {
                    detail.text.clone()
                };
                let shared_by = if detail.computer.is_empty() {
                    format!("Shared by {}", detail.shared_by)
                } else {
                    format!("Shared by {} from {}", detail.shared_by, detail.computer)
                };
                let mut row = v_flex()
                    .id(("groups-detail", index))
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.compact)
                    .p(t.space.compact)
                    .sovra_surface(Surface::Subtle, cx)
                    .child(
                        div()
                            .id(("groups-detail-text", index))
                            .test_support()
                            .role(gpui_kit::Role::Note)
                            .aria_label(detail_text.clone())
                            .whitespace_normal()
                            .sovra_text(TextRole::Body, cx)
                            .child(detail_text),
                    )
                    .child(
                        caption(shared_by.clone(), cx)
                            .id(("groups-detail-by", index))
                            .test_support()
                            .role(gpui_kit::Role::Note)
                            .aria_label(shared_by),
                    );
                if let Some(status) = status_label(detail) {
                    row = row.child(h_flex().child(pill(status, cx)));
                }
                if let Some(label) = self.groups.space_label(&detail.space) {
                    row = row.child(
                        h_flex().child(
                            pill(label.clone(), cx)
                                .id(("groups-detail-space", index))
                                .aria_label(label)
                                .test_support(),
                        ),
                    );
                }
                if detail.usable() && correcting == Some(id) {
                    let targets = correction_targets(detail);
                    let sending = correction_sent == Some(id);
                    let unchanged = correction_text.trim() == detail.text.trim();
                    let valid = check_share(&correction_text, &[]).is_ok() && !unchanged;
                    let explain = if targets.len() > 1 {
                        "Write the right words. They replace every version people disagree about. Everyone sees the corrected note; the old ones stay in history."
                    } else {
                        "Write the right words. Everyone sees the corrected note instead; the old one stays in history."
                    };
                    row = row.child(
                        v_flex()
                            .id(("groups-correct-form", index))
                            .test_support()
                            .w_full()
                            .min_w_0()
                            .gap(t.space.small)
                            .child(words(explain, cx))
                            .child(
                                Input::new(&self.groups_form.correction)
                                    .id("groups-correct-input")
                                    .aria_label("The right words for this note"),
                            )
                            .when(sending, |form| {
                                form.child(caption("Saving the correction… Your words stay here until it's saved.", cx))
                            })
                            .child(
                                h_flex()
                                    .flex_wrap()
                                    .gap(t.space.small)
                                    .child(
                                        design::primary_button(
                                            ("groups-correct-save", index),
                                            if sending { "Saving…" } else { "Save correction" },
                                            cx,
                                        )
                                        .accessibility_label("Save the corrected note for everyone")
                                        .disabled(sending || !valid)
                                        .on_click(cx.listener(move |view, _, _, cx| {
                                            let text = value(&view.groups_form.correction, cx);
                                            if view.groups_form.correction_sent.is_some()
                                                || check_share(&text, &[]).is_err()
                                            {
                                                return;
                                            }
                                            let sent = cx
                                                .global::<RuntimeClient>()
                                                .0
                                                .send(Command::Group(GroupCommand::Correct {
                                                    details: targets.clone(),
                                                    text,
                                                }))
                                                .is_ok();
                                            if sent {
                                                view.groups_form.correction_sent = Some(id);
                                                view.groups.problem = None;
                                            } else {
                                                view.groups.problem = Some(sovra_core::group::GroupProblem::Other(
                                                    "Correcting isn't available right now. Your words are still here; try again.".into(),
                                                ));
                                            }
                                            cx.notify();
                                        })),
                                    )
                                    .child(
                                        design::button(("groups-correct-cancel", index), "Cancel", cx)
                                            .small()
                                            .ghost()
                                            .accessibility_label("Stop correcting this note")
                                            .disabled(sending)
                                            .on_click(cx.listener(|view, _, _, cx| {
                                                view.groups_form.correcting = None;
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    );
                } else if detail.usable() {
                    let mut actions = h_flex().flex_wrap().gap(t.space.small);
                    if can_add {
                        let words_now = detail.text.clone();
                        actions = actions.child(
                            design::button(("groups-correct", index), "✏️ Correct", cx)
                                .small()
                                .accessibility_label("Correct this note: write the right words")
                                .disabled(correction_sent.is_some())
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    let words_now = words_now.clone();
                                    view.groups_form.correction.update(cx, |input, cx| {
                                        input.set_value(words_now, window, cx);
                                    });
                                    view.groups_form.correcting = Some(id);
                                    cx.notify();
                                })),
                        );
                    }
                    if !mine && can_add {
                        actions = actions.child(
                            design::button(("groups-agree", index), "👍 I agree", cx)
                                .small()
                                .accessibility_label("I agree this note is right")
                                .on_click(cx.listener(move |_, _, _, cx| send(GroupCommand::Agree { detail: id }, cx))),
                        );
                    }
                    if mine || manage {
                        actions = actions
                            .child(
                                design::button(("groups-withdraw", index), "Stop sharing with everyone", cx)
                                    .small()
                                    .accessibility_label("Stop sharing this note; Sovra stops using it for everyone")
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        send(GroupCommand::Withdraw { detail: id }, cx);
                                    })),
                            )
                            .child(if confirm.as_deref() == Some(erase_key.as_str()) {
                                design::button(
                                    ("groups-erase-yes", index),
                                    "Yes, delete it from every computer",
                                    cx,
                                )
                                .small()
                                .accessibility_label("Yes, delete this note's words from every computer in the group")
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.groups_form.confirm_remove = None;
                                    send(GroupCommand::Erase { detail: id }, cx);
                                }))
                            } else {
                                design::button(("groups-erase", index), "Delete for everyone…", cx)
                                    .small()
                                    .accessibility_label("Delete this note's words from every computer in the group; asks first")
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        view.groups_form.confirm_remove = Some(erase_key.clone());
                                        cx.notify();
                                    }))
                            });
                    }
                    row = row.child(actions);
                }
                row
            }))
            .children(more)
    }
}

/// Wall-clock milliseconds, for "expires in about N minutes" only.
pub(crate) fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}

impl ModelsView {
    /// "Ask the group": federated recall. Memory stays on each computer; a question
    /// goes out and a few attributed answers come back. Both directions are separate
    /// choices, and both start off.
    fn render_federated(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let settings = self.groups.federated;
        let mut section = v_flex()
            .id("groups-federated")
            .test_support()
            .w_full()
            .gap(t.space.medium)
            .child(
                v_flex()
                    .w_full()
                    .gap(t.space.small)
                    .p(t.space.compact)
                    .sovra_surface(Surface::Subtle, cx)
                    .child(
                        Input::new(&self.groups_form.ask)
                            .id("groups-ask-input")
                            .aria_label("Ask your group's memories"),
                    )
                    .children(draft_examples(&self.groups_form.ask, [
                        ("groups-ask-date", "Meeting time", "When is our next meeting?"),
                        ("groups-ask-contact", "Contact", "Who is our plumber?"),
                    ], cx))
                    .child(h_flex().child(
                        design::primary_button("groups-ask", if self.groups_form.asking.is_some() { "Asking…" } else { "Ask my group" }, cx)
                        .disabled(self.groups_form.asking.is_some() || value(&self.groups_form.ask, cx).is_empty())
                        .on_click(
                            cx.listener(|view, _, _, cx| {
                                let question = value(&view.groups_form.ask, cx);
                                if question.is_empty() || view.groups_form.asking.is_some() {
                                    return;
                                }
                                // The question stays typed until its answers arrive.
                                let command = GroupCommand::AskGroup {
                                    question: question.clone(),
                                };
                                view.groups_form.asking = sent(command, cx).then_some(question);
                                cx.notify();
                            }),
                        ),
                    ))
                    .children(self.groups_form.asking.as_ref().map(|question| {
                        let line = format!("Asking your group: {question}");
                        caption(line.clone(), cx)
                            .id("groups-asking")
                            .role(gpui_kit::Role::Status)
                            .aria_label(line)
                            .test_support()
                    }))
                    .child(words(
                        "Your question is sent to the computers in your group that have answering turned on.",
                        cx,
                    )),
            );
        // While a new question is out, the last question's answers would read as its own.
        if let Some((question, answers)) = &self.groups.answers
            && self.groups_form.asking.is_none()
        {
            let mut list = v_flex()
                .id("groups-answers")
                .test_support()
                .w_full()
                .gap(t.space.compact)
                .p(t.space.small)
                .sovra_surface(Surface::Subtle, cx)
                .child(heading(format!("You asked: {question}"), cx));
            if answers.is_empty() {
                list = list.child(words(
                    "No answers came back. Their computers may be switched off, or they haven't turned on Answer questions from my group.",
                    cx,
                ));
            }
            for (index, answer) in answers.iter().enumerate() {
                let from = format!("From {}'s memory · {}", answer.from, answer.computer);
                list = list.child(
                    v_flex()
                        .id(("groups-answer", index))
                        .test_support()
                        .role(gpui_kit::Role::Note)
                        .aria_label(format!("{}. {from}", answer.statement))
                        .min_w_0()
                        .child(
                            div()
                                .whitespace_normal()
                                .sovra_text(TextRole::Body, cx)
                                .child(answer.statement.clone()),
                        )
                        .child(caption(from, cx)),
                );
            }
            section = section.child(list);
        }
        section = section
            .child(heading("Your choices", cx))
            .child(switch_row(
                "Answer questions from my group",
                "When on, people in your group can get answers from what you have told Sovra on this computer. Only a few short answers go back, with your name on them. Everything else stays here.",
                settings.answer,
                design::button(
                    "groups-federated-answer",
                    if settings.answer { "Turn off" } else { "Turn on" },
                    cx,
                )
                .accessibility_label(if settings.answer {
                    "Answer questions from my group: on. Turn off"
                } else {
                    "Answer questions from my group: off. Turn on"
                })
                .on_click(cx.listener(move |_, _, _, cx| {
                    send(
                        GroupCommand::SetFederated(FederatedSettings {
                            answer: !settings.answer,
                            ..settings
                        }),
                        cx,
                    );
                })),
                cx,
            ))
            .child(switch_row(
                "Ask the group while I chat",
                "When on, your helper also asks the group's computers when it doesn't know something you asked in a chat.",
                settings.ask,
                design::button(
                    "groups-federated-ask",
                    if settings.ask { "Turn off" } else { "Turn on" },
                    cx,
                )
                .accessibility_label(if settings.ask {
                    "Ask the group while I chat: on. Turn off"
                } else {
                    "Ask the group while I chat: off. Turn on"
                })
                .on_click(cx.listener(move |_, _, _, cx| {
                    send(
                        GroupCommand::SetFederated(FederatedSettings {
                            ask: !settings.ask,
                            ..settings
                        }),
                        cx,
                    );
                })),
                cx,
            ));
        if !self.groups.recent_asks.is_empty() {
            let mut log = v_flex()
                .id("groups-asked-log")
                .test_support()
                .w_full()
                .gap(t.space.compact)
                .child(heading("Questions your group asked this computer", cx));
            for (index, ask) in self.groups.recent_asks.iter().take(10).enumerate() {
                let answered = match ask.answered {
                    0 => "no answer sent".to_owned(),
                    1 => "1 answer sent".to_owned(),
                    n => format!("{n} answers sent"),
                };
                let asked_line = format!(
                    "{} ({}): “{}” — {answered}",
                    ask.asked_by, ask.computer, ask.question
                );
                log = log.child(
                    div()
                        .id(("groups-asked", index))
                        .test_support()
                        .role(gpui_kit::Role::Note)
                        .aria_label(asked_line.clone())
                        .whitespace_normal()
                        .child(caption(asked_line, cx)),
                );
            }
            section = section.child(log);
        }
        section
    }
}

impl ModelsView {
    /// Departments: who is in each, and for admins, making or changing one.
    fn render_departments(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let mut section = v_flex()
            .id("groups-departments")
            .test_support()
            .w_full()
            .gap(t.space.compact);
        let Some(group) = self.groups.group.as_ref() else {
            return section;
        };
        let name_of = |person: &sovra_core::group::PersonId| {
            group
                .people
                .get(person)
                .map_or_else(|| "someone who left".to_owned(), |m| m.name.clone())
        };
        section = section.child(heading("Your circles", cx));
        if group.departments.is_empty() {
            section = section.child(words(
                "None yet. Most families don't need any; they're handy at work.",
                cx,
            ));
        }
        for (index, department) in group.departments.values().enumerate() {
            let members: Vec<String> = department.members.iter().map(&name_of).collect();
            let line = if members.is_empty() {
                format!("⭕ {} — nobody yet", department.name)
            } else {
                format!("⭕ {} — {}", department.name, members.join(", "))
            };
            section = section.child(
                div()
                    .id(("groups-department", index))
                    .test_support()
                    .role(gpui_kit::Role::Note)
                    .aria_label(line.clone())
                    .whitespace_normal()
                    .child(caption(line, cx)),
            );
        }
        if !self.groups.can_manage() {
            return section.child(words("Only an admin can make or change a circle.", cx));
        }
        let ticked = &self.groups_form.department_members;
        let mut people = h_flex()
            .id("groups-department-people")
            .flex_wrap()
            .gap(t.space.small);
        // A big group lists a few names, and the ticked ones, until asked for all.
        let everyone = group.people.len();
        let all =
            self.groups_form.whole_lists.contains(&Picker::Circle) || everyone <= PICKER_NAMES;
        for (index, member) in group.people.values().enumerate() {
            let person = member.person;
            if !all && index >= PICKER_NAMES && !ticked.contains(&person) {
                continue;
            }
            people = people.child(
                design::button(("groups-department-person", index), member.name.clone(), cx)
                    .small()
                    .selected(ticked.contains(&person))
                    .toggled(ticked.contains(&person))
                    .accessibility_label(format!("Put {} in this circle", member.name))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        let members = &mut view.groups_form.department_members;
                        if !members.remove(&person) {
                            members.insert(person);
                        }
                        cx.notify();
                    })),
            );
        }
        if !all {
            people = people.child(
                design::button(
                    "groups-department-everyone",
                    format!("Show all {everyone} people"),
                    cx,
                )
                .small()
                .ghost()
                .on_click(cx.listener(|view, _, _, cx| {
                    view.groups_form.whole_lists.insert(Picker::Circle);
                    cx.notify();
                })),
            );
        }
        let circle_problem = self.groups_form.circle_problem;
        section.child(
            v_flex()
                .w_full()
                .gap(t.space.small)
                .p(t.space.compact)
                .sovra_surface(Surface::Subtle, cx)
                .child(heading("Make or change a circle", cx))
                .child(field(
                    "groups-department-name",
                    "1. What should the circle be called?",
                    &self.groups_form.department_name,
                    "Typing the name of a circle you already have changes who is in it.",
                    cx,
                ))
                .child(caption("2. Tap the people who belong in it, then press Save circle", cx))
                .child(people)
                .child(h_flex().child(
                    design::primary_button("groups-department-save", "Save circle", cx)
                    .on_click(cx.listener(|view, _, _, cx| {
                        let name = value(&view.groups_form.department_name, cx);
                        // A circle already shown under this name keeps its id.
                        let slug = sovra_core::swarm::department::DepartmentId::resolve(
                            &name,
                            view.groups
                                .group
                                .iter()
                                .flat_map(|group| group.departments.values())
                                .map(|circle| (&circle.slug, circle.name.as_str())),
                        );
                        let Some(slug) = slug else {
                            view.groups_form.circle_problem =
                                Some("A circle's name needs at least one letter or number.");
                            cx.notify();
                            return;
                        };
                        view.groups_form.circle_problem = None;
                        // The name and the ticks stay until the circle is saved.
                        let members = view.groups_form.department_members.clone();
                        let command = GroupCommand::SetDepartment {
                            slug: slug.clone(),
                            name: name.clone(),
                            members: members.clone(),
                        };
                        view.groups_form.circle_sent =
                            sent(command, cx).then_some((slug, name, members));
                        cx.notify();
                    })),
                ))
                .children(circle_problem.map(|problem| {
                    caption(problem, cx)
                        .id("groups-department-problem")
                        .role(gpui_kit::Role::Status)
                        .aria_label(problem)
                        .test_support()
                        .text_color(cx.theme().danger)
                }))
                .child(words(
                    "Someone taken out of a circle stops getting its new notes. Notes they already had stay on their computer.",
                    cx,
                )),
        )
    }

    /// This computer's signed history of what it shared and gave out. Read-only:
    /// nothing here can change the record.
    fn render_audit(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let summary = &self.groups.audit;
        let headline = summary.headline();
        let mut section = v_flex()
            .id("groups-audit")
            .test_support()
            .w_full()
            .gap(t.space.compact)
            .child(
                div()
                    .id("groups-audit-headline")
                    .test_support()
                    .role(gpui_kit::Role::Note)
                    .aria_label(headline.clone())
                    .whitespace_normal()
                    .p(t.space.compact)
                    .sovra_surface(Surface::Subtle, cx)
                    .child(heading(headline, cx)),
            );
        if let Some(line) = summary.witness_line() {
            section = section.child(
                div()
                    .id("groups-audit-witnesses")
                    .test_support()
                    .role(gpui_kit::Role::Note)
                    .aria_label(line.clone())
                    .whitespace_normal()
                    .child(caption(line, cx)),
            );
        }
        if let Some(line) = summary.fleet_line() {
            section = section.child(
                div()
                    .id("groups-audit-fleet")
                    .test_support()
                    .role(gpui_kit::Role::Note)
                    .aria_label(line.clone())
                    .whitespace_normal()
                    .child(caption(line, cx)),
            );
        }
        for (index, line) in summary.recent.iter().enumerate() {
            section = section.child(
                div()
                    .id(("groups-audit-line", index))
                    .test_support()
                    .role(gpui_kit::Role::Note)
                    .aria_label(line.words.clone())
                    .whitespace_normal()
                    .child(caption(line.words.clone(), cx)),
            );
        }
        section.child(words(
            "For the curious: only a fingerprint of the words is kept, never the words themselves, and every record is signed by this computer.",
            cx,
        ))
    }

    /// Helpers and schedules people shared: read the words, then use your own copy.
    /// Makes this person's own copy of a shared helper, schedule or skill.
    fn use_shared_template(&self, id: OpHash, cx: &mut Context<Self>) {
        let Some(shared) = self.groups.templates.iter().find(|shared| shared.id == id) else {
            return;
        };
        let command = match shared.template.clone() {
            sovra_core::group::Template::Helper {
                name,
                icon,
                role,
                tagline,
                instructions,
                expertise,
                personality,
            } => Command::Teams(sovra_core::teams::TeamCommand::SaveMember(
                sovra_core::teams::TeamMember {
                    id: shared.helper_id(),
                    name,
                    icon,
                    role,
                    tagline,
                    instructions,
                    expertise,
                    conductor: false,
                    active: true,
                    builtin: false,
                    personality,
                },
            )),
            sovra_core::group::Template::Schedule {
                name,
                cadence,
                prompt,
            } => Command::Schedule(sovra_core::ScheduleCommand::Create {
                name,
                cadence,
                prompt,
                send: None,
            }),
            sovra_core::group::Template::Skill {
                name,
                description,
                instructions,
            } => Command::Skills(sovra_core::skills::SkillCommand::Save(Box::new(
                shared_skill(shared.helper_id(), name, description, instructions),
            ))),
        };
        let _ = cx.global::<RuntimeClient>().0.send(command);
    }

    fn render_templates(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let manage = self.groups.can_manage();
        let my_person = self.groups.my_person();
        let mut section = v_flex()
            .id("groups-templates")
            .test_support()
            .w_full()
            .gap(t.space.compact)
            .child(words(
                "Using one makes your own copy on this computer. It can't do anything on your computer until you choose to use it.",
                cx,
            ));
        let mut shown = self
            .groups
            .templates
            .iter()
            .filter(|shared| shared.is_latest())
            .enumerate()
            .peekable();
        if shown.peek().is_none() {
            return section.child(words(
                "Nothing shared yet. When someone shares a helper, skill or schedule, it shows up here.",
                cx,
            ));
        }
        for (index, shared) in shown {
            let mine = shared.person.is_some() && shared.person == my_person;
            let id = shared.id;
            let (title, kind, use_label) = match &shared.template {
                sovra_core::group::Template::Helper {
                    icon, name, role, ..
                } => (
                    format!("{icon} {name}"),
                    format!("Helper · {role}"),
                    "Use this helper",
                ),
                sovra_core::group::Template::Schedule { name, cadence, .. } => (
                    name.clone(),
                    format!("Schedule · {cadence}"),
                    "Add to my schedules",
                ),
                sovra_core::group::Template::Skill { name, .. } => {
                    (name.clone(), "Skill".to_owned(), "Use this skill")
                }
            };
            let mut caption_text = format!("{kind} · shared by {}", shared.shared_by);
            if let Some(label) = self.groups.space_label(&shared.space) {
                caption_text.push_str(" · ");
                caption_text.push_str(&label.to_lowercase());
            }
            // The copy is made when the button is pressed, not on every draw.
            let use_button = design::button(("groups-template-use", index), use_label, cx)
                .small()
                .on_click(cx.listener(move |view, _, _, cx| view.use_shared_template(id, cx)));
            let mut actions = h_flex().flex_wrap().gap(t.space.small).child(use_button);
            if mine || manage {
                actions = actions.child(
                    design::button(("groups-template-withdraw", index), "Stop sharing", cx)
                        .ghost()
                        .xsmall()
                        .on_click(cx.listener(move |_, _, _, cx| {
                            send(GroupCommand::Withdraw { detail: id }, cx);
                        })),
                );
            }
            let body = shared.template.body().to_owned();
            section = section.child(
                v_flex()
                    .id(("groups-template", index))
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.compact)
                    .p(t.space.compact)
                    .sovra_surface(Surface::Subtle, cx)
                    .child(
                        heading(title.clone(), cx)
                            .id(("groups-template-title", index))
                            .test_support()
                            .role(gpui_kit::Role::Note)
                            .aria_label(format!("{title}. {caption_text}")),
                    )
                    .child(caption(caption_text, cx))
                    .child(
                        div()
                            .id(("groups-template-words", index))
                            .test_support()
                            .role(gpui_kit::Role::Note)
                            .aria_label(body.clone())
                            .whitespace_normal()
                            .sovra_text(TextRole::Caption, cx)
                            .child(body),
                    )
                    .child(actions),
            );
        }
        section
    }
}

/// A shared skill as this person's own: no tools (they grant those here), off the
/// automatic list until they choose, under a stable name so using it twice updates it.
fn shared_skill(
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
        metadata: std::collections::BTreeMap::new(),
    }
}

impl ModelsView {
    /// "Borrow an AI": work handoff. A computer with no AI can ask a free one in the
    /// group; a helping computer answers in words only, without tools.
    fn render_work(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let settings = self.groups.work;
        let mut section = v_flex()
            .id("groups-work")
            .test_support()
            .w_full()
            .gap(t.space.compact)
            .child(heading("Your choices for this computer", cx))
            .child(switch_row(
                "Help the group train",
                "Turn this on to let this computer help when someone in your group trains a model with the group. It joins in by itself while this computer is idle, and it stays on until you turn it off. It works on pieces of the text they chose and sends back only what it learned. Your own chats, memories, files and shared notes are never used. Answering questions or lending this computer's AI does not turn it on. Finished models from your group arrive either way.",
                self.groups.training_help,
                design::button(
                    "groups-training-help",
                    if self.groups.training_help {
                        "Turn off"
                    } else {
                        "Turn on"
                    },
                    cx,
                )
                .accessibility_label(if self.groups.training_help {
                    "Help the group train: on. Turn off"
                } else {
                    "Help the group train: off. Turn on"
                })
                .on_click(cx.listener(move |view, _, _, cx| {
                    send(
                        GroupCommand::SetTrainingHelp(!view.groups.training_help),
                        cx,
                    );
                })),
                cx,
            ))
            .child(switch_row(
                "Lend this computer's AI",
                "Turn this on if this computer has an AI set up. Computers in the group without one can then use it. Any AI costs come from this computer's AI account. It never opens your files or what Sovra remembers for someone else.",
                settings.help_others,
                design::button(
                    "groups-work-help",
                    if settings.help_others { "Turn off" } else { "Turn on" },
                    cx,
                )
                .accessibility_label(if settings.help_others {
                    "Lend this computer's AI: on. Turn off"
                } else {
                    "Lend this computer's AI: off. Turn on"
                })
                .on_click(cx.listener(move |_, _, _, cx| {
                    send(
                        GroupCommand::SetWork(sovra_core::group::WorkSettings {
                            help_others: !settings.help_others,
                            ..settings
                        }),
                        cx,
                    );
                })),
                cx,
            ))
            .child(switch_row(
                "Borrow an AI when this computer has none",
                "Turn this on if this computer has no AI of its own. Your chats are then answered by another computer in the group that is switched on and lending its AI.",
                settings.use_group,
                design::button(
                    "groups-work-use",
                    if settings.use_group { "Turn off" } else { "Turn on" },
                    cx,
                )
                .accessibility_label(if settings.use_group {
                    "Borrow an AI when this computer has none: on. Turn off"
                } else {
                    "Borrow an AI when this computer has none: off. Turn on"
                })
                .on_click(cx.listener(move |_, _, _, cx| {
                    send(
                        GroupCommand::SetWork(sovra_core::group::WorkSettings {
                            use_group: !settings.use_group,
                            ..settings
                        }),
                        cx,
                    );
                })),
                cx,
            ));
        if !self.groups.recent_work.is_empty() {
            let mut log = v_flex()
                .id("groups-work-log")
                .test_support()
                .w_full()
                .gap(t.space.compact)
                .child(heading("Chats this computer answered for the group", cx));
            for (index, job) in self.groups.recent_work.iter().take(10).enumerate() {
                let line = format!(
                    "{} ({}) · {}",
                    job.asked_by,
                    job.computer,
                    if job.answered {
                        "answered"
                    } else {
                        "could not answer"
                    }
                );
                log = log.child(
                    div()
                        .id(("groups-work-job", index))
                        .aria_label(line.clone())
                        .test_support()
                        .child(caption(line, cx)),
                );
            }
            section = section.child(log);
        }
        section
    }
}
