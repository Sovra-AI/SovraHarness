//! The bell: a small icon at the top right with the number of new items, opening
//! the list of things Sovra has to tell (a new version ready, a scheduled task
//! that did not finish). Beside it, only while a new version waits, a quiet
//! **Update** pill that restarts Sovra into it with one click.
//!
//! Calm by design: nothing here pops up or steals focus. The computer's own
//! notification ([`crate::system_notices`]) appears only for important news and only
//! while Sovra's window is not in front. Closing the list marks what was shown as read.

use std::fmt::Write as _;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, button::ButtonVariants as _, h_flex,
    popover::Popover, v_flex,
};
use gpui_kit::{
    Anchor, AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    Role, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div,
    prelude::FluentBuilder as _,
};
use sovra_core::notifications::{
    EXTERNAL_PREFIX, Notification, NotificationAction, NotificationCommand, NotificationKind,
    agent_key, external_agent, when, workflow_question_key,
};
use sovra_core::updates::{UpdateCommand, UpdateStatus};
use sovra_core::{Command, NavTab, Timestamp};

use crate::RuntimeClient;
use crate::design::{self, SovraStyled as _, Surface, TextRole};
use crate::shell::Shell;

/// Shown while the list is open; closing it marks what was seen as read.
pub(crate) struct NotificationsUi {
    pub(crate) open: bool,
    /// Has the keyboard when the button that had it went with its item.
    focus: gpui_kit::FocusHandle,
    scroll: gpui_kit::ScrollHandle,
}

impl NotificationsUi {
    pub(crate) fn new(cx: &App) -> Self {
        Self {
            open: false,
            focus: cx.focus_handle(),
            scroll: gpui_kit::ScrollHandle::new(),
        }
    }
}

impl Shell {
    pub(crate) fn notification_command(command: NotificationCommand, cx: &mut App) {
        let _ = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Notifications(command));
    }

    pub(crate) fn update_command(&mut self, command: UpdateCommand, cx: &mut Context<Self>) {
        if command == UpdateCommand::Install {
            crate::leaving::request_update(cx);
        } else {
            let _ = cx
                .global::<RuntimeClient>()
                .0
                .send(Command::Updates(command));
        }
        self.refresh(cx);
    }

    pub(crate) fn open_notifications(&mut self, cx: &mut Context<Self>) {
        self.notifications_ui.open = true;
        self.refresh(cx);
    }

    fn set_notifications_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.notifications_ui.open && !open && self.state.notifications.unread() > 0 {
            Self::notification_command(NotificationCommand::MarkAllRead, cx);
        }
        self.notifications_ui.open = open;
        self.refresh(cx);
    }

    fn run_notification_action(&mut self, action: &NotificationAction, cx: &mut Context<Self>) {
        match action {
            NotificationAction::InstallUpdate { .. } => {
                self.update_command(UpdateCommand::Install, cx);
            }
            NotificationAction::OpenProjectBoard { project } => {
                self.set_notifications_open(false, cx);
                self.open_project_board(project, cx);
            }
            NotificationAction::OpenSchedules => {
                self.set_notifications_open(false, cx);
                self.select_tab(NavTab::Schedules, cx);
            }
            NotificationAction::OpenAgent { session_id } => {
                self.set_notifications_open(false, cx);
                self.open_coding_agent(session_id, cx);
            }
        }
    }

    /// Shows one coding agent, from the bell, a computer notification or a phone.
    pub(crate) fn open_coding_agent(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if session_id.starts_with(EXTERNAL_PREFIX) {
            if crate::remote_control_view::is_remote_input(cx) {
                return;
            }
            let Some(agent) = external_agent(session_id, &self.state.code.board.terminal.agents)
            else {
                self.open_notifications(cx);
                return;
            };
            self.code_view.update(cx, |view, cx| {
                view.open_external_notification(&agent.id, &agent.project, cx);
            });
            Self::notification_command(
                NotificationCommand::MarkRead {
                    key: agent_key(session_id),
                },
                cx,
            );
        } else {
            self.code_view
                .update(cx, |view, cx| view.open_agent(session_id, cx));
        }
        self.select_tab(NavTab::Code, cx);
    }

    /// The **Update** pill: one click restarts into the new version, unless a
    /// helper is still answering, when it opens the list to say so first.
    fn click_update_pill(&mut self, cx: &mut Context<Self>) {
        if self.state.is_generating {
            self.open_notifications(cx);
        } else {
            self.update_command(UpdateCommand::Install, cx);
        }
    }
}

fn kind_icon(kind: NotificationKind) -> IconName {
    match kind {
        NotificationKind::Update => IconName::Download,
        NotificationKind::Schedule => IconName::CalendarClock,
        NotificationKind::General => IconName::Info,
        NotificationKind::Agent => IconName::Bot,
        NotificationKind::Workflow => IconName::Workflow,
    }
}

pub(crate) fn now() -> Timestamp {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        });
    Timestamp(millis)
}

/// "Notifications" plus how many are new, for screen readers and tooltips.
fn bell_label(unread: usize) -> String {
    match unread {
        0 => "Notifications".to_owned(),
        1 => "Notifications, 1 new".to_owned(),
        count => format!("Notifications, {count} new"),
    }
}

/// The bell with its count, opening the list. `anchor` is the corner the list
/// grows from: the top bar opens it downwards, the status bar upwards.
pub(crate) fn bell(
    shell: &Shell,
    anchor: Anchor,
    reserve_titlebar_controls: bool,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let unread = shell.state.notifications.unread();
    let label = bell_label(unread);
    let icon = Icon::new(IconName::Bell).small().text_color(if unread > 0 {
        cx.theme().foreground
    } else {
        t.text_secondary
    });
    // The count rides on the bell's top-right corner, as in other apps; it is a
    // child of the button so the whole thing stays one control.
    // The same digits are the visible count and the badge name, so a test (and a
    // screen reader) fails closed if the number is dropped.
    let count = if unread > 9 {
        "9+".to_owned()
    } else {
        unread.to_string()
    };
    let badge = (unread > 0).then(|| {
        h_flex()
            .id("notifications-badge")
            .aria_label(count.clone())
            .test_support()
            .absolute()
            .top(-t.space.hair)
            .right(-t.space.hair)
            .min_w(t.layout.badge_size)
            .h(t.layout.badge_size)
            .px(t.space.hair)
            .justify_center()
            .items_center()
            .rounded(t.radius.pill)
            .bg(cx.theme().danger)
            .text_color(cx.theme().danger_foreground)
            .text_xs()
            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
            .child(count)
    });
    let trigger = design::button("notifications-bell", "", cx)
        .ghost()
        .xsmall()
        // Like the other top-bar controls: as tall as the bar, never taller, so it
        // fits the native title bar at 200% text too.
        .min_h_0()
        .h_full()
        .px(if reserve_titlebar_controls {
            t.space.compact
        } else {
            t.space.hair
        });
    let trigger = if reserve_titlebar_controls {
        // Leave room for the operating system's window buttons in the title bar.
        trigger.mr(t.space.small)
    } else {
        trigger
    };
    let trigger = trigger
        .tooltip(label.clone())
        .accessibility_label(label)
        .child(div().relative().flex_shrink_0().child(icon).children(badge));
    let view = cx.entity().downgrade();
    Popover::new("notifications-popover")
        .anchor(anchor)
        .trigger_style(gpui_kit::StyleRefinement::default().h_full())
        .open(shell.notifications_ui.open)
        .on_open_change(cx.listener(|shell, open, _, cx| {
            shell.set_notifications_open(*open, cx);
        }))
        .trigger(trigger)
        .content(move |_, _, cx| {
            view.update(cx, |shell, cx| panel(shell, cx).into_any_element())
                .unwrap_or_else(|_| div().into_any_element())
        })
        .into_any_element()
}

/// The quiet pill beside the bell while a new version waits for a restart.
pub(crate) fn update_pill(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let version = shell.state.updates.ready_version()?.to_owned();
    let tip = format!("Sovra {version} is ready. Click to restart and update.");
    Some(
        design::title_button("update-ready-pill", "Update", cx)
            .primary()
            .icon(IconName::Download)
            .tooltip(tip.clone())
            .accessibility_label(tip)
            .on_click(cx.listener(|shell, _, _, cx| shell.click_update_pill(cx)))
            .into_any_element(),
    )
}

fn panel(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let muted = cx.theme().muted_foreground;
    let inbox = &shell.state.notifications;
    let unread = inbox.unread();
    let now = now();
    let header = h_flex()
        .w_full()
        .gap(t.space.small)
        .justify_between()
        .items_center()
        .px(t.space.medium)
        .pt(t.space.medium)
        .pb(t.space.small)
        .child(
            div()
                .id("notifications-title")
                .test_support()
                .min_w_0()
                .truncate()
                .sovra_text(TextRole::SectionTitle, cx)
                .child("Notifications"),
        )
        .children((unread > 0).then(|| {
            design::button("notifications-mark-all-read", "Mark all as read", cx)
                .ghost()
                .xsmall()
                .icon(IconName::CheckCheck)
                .accessibility_label("Mark all notifications as read")
                .on_click(cx.listener(|_, _, _, cx| {
                    Shell::notification_command(NotificationCommand::MarkAllRead, cx);
                }))
                .map(design::in_sight)
        }));
    let items = inbox.items().to_vec();
    let list: AnyElement = if items.is_empty() {
        empty(cx).into_any_element()
    } else {
        v_flex()
            .id("notifications-list")
            .test_support()
            .w_full()
            .px(t.space.snug)
            .gap(t.space.hair)
            .children(
                items
                    .into_iter()
                    .enumerate()
                    .map(|(index, item)| row(shell, index, &item, now, cx)),
            )
            .into_any_element()
    };
    let updates = &shell.state.updates;
    let progress = match &updates.status {
        UpdateStatus::Downloading { .. } | UpdateStatus::Installing { .. } => true,
        UpdateStatus::Unavailable { .. }
        | UpdateStatus::Idle
        | UpdateStatus::Checking
        | UpdateStatus::UpToDate
        | UpdateStatus::Ready { .. }
        | UpdateStatus::Failed { .. } => false,
    };
    let can_check = updates.can_check();
    let footer = h_flex()
        .w_full()
        .flex_wrap()
        .gap(t.space.small)
        .justify_between()
        .items_center()
        .px(t.space.medium)
        .py(t.space.small)
        .border_t_1()
        .border_color(cx.theme().border)
        .child(
            div()
                .id("notifications-update-summary")
                .test_support()
                .flex_1()
                .min_w_0()
                .sovra_text(TextRole::Caption, cx)
                .text_color(if progress {
                    cx.theme().foreground
                } else {
                    muted
                })
                .child(updates.summary()),
        )
        .children(can_check.then(|| {
            design::button("notifications-check-updates", "Check for updates", cx)
                .ghost()
                .xsmall()
                .icon(IconName::RefreshCw)
                .on_click(cx.listener(|shell, _, _, cx| {
                    shell.update_command(UpdateCommand::CheckNow, cx);
                }))
                .map(design::in_sight)
        }));
    v_flex()
        .id("notifications-panel")
        .test_support()
        .role(Role::Group)
        .aria_label("Notifications")
        .track_focus(&shell.notifications_ui.focus)
        .w(design::fit_within(
            shell.window_rems.0,
            t.layout.popover_reserve,
            t.layout.notification_panel_width,
        ))
        // Never taller than the room below the top bar (a small window, or large
        // text). The whole panel scrolls as one, so in a tiny window the list is not
        // squeezed between a fixed heading and footer.
        .max_h(design::fit_within(
            shell.window_rems.1,
            t.layout.popover_reserve,
            t.layout.notification_panel_max_height,
        ))
        .min_h_0()
        .overflow_y_scroll()
        .child(header)
        .child(list)
        .child(footer)
        .map(|panel| design::follows_keyboard(&shell.notifications_ui.scroll, panel))
}

fn empty(cx: &Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    v_flex()
        .id("notifications-empty")
        .test_support()
        .w_full()
        .items_center()
        .gap(t.space.small)
        .px(t.space.large)
        .py(t.space.extra)
        .child(
            Icon::new(IconName::Bell)
                .size(t.layout.icon_medium)
                .text_color(t.text_secondary),
        )
        .child(
            div()
                .sovra_text(TextRole::Body, cx)
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .child("You’re all caught up"),
        )
        .child(
            div()
                .text_center()
                .sovra_text(TextRole::Caption, cx)
                .text_color(cx.theme().muted_foreground)
                .child("Sessions that need you, scheduled tasks that didn’t finish and new versions of Sovra show up here."),
        )
}

fn row(
    shell: &Shell,
    index: usize,
    item: &Notification,
    now: Timestamp,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let muted = cx.theme().muted_foreground;
    let mut meta = when(now, item.at);
    if item.count > 1 {
        let _ = write!(meta, " · {} times", item.count);
    }
    let action = item.action.clone().map(|action| {
        let installing = matches!(shell.state.updates.status, UpdateStatus::Installing { .. });
        let label = action.label();
        let button = match &action {
            NotificationAction::InstallUpdate { version } => {
                // Enabled while that version is downloading and once it is checked.
                // A failed check retracts the item; this also refuses a click that
                // would claim a package which is not the one being installed.
                let offered = shell.state.updates.installable_version() == Some(version.as_str());
                design::primary_button(
                    gpui_kit::SharedString::from(format!("notification-action-{index}")),
                    label,
                    cx,
                )
                .small()
                .loading(installing)
                .disabled(installing || !offered)
            }
            NotificationAction::OpenProjectBoard { .. }
            | NotificationAction::OpenSchedules
            | NotificationAction::OpenAgent { .. } => design::button(
                gpui_kit::SharedString::from(format!("notification-action-{index}")),
                label,
                cx,
            )
            .outline()
            .small(),
        };
        button
            .accessibility_label(format!("{label}: {}", item.title))
            .on_click(cx.listener(move |shell, _, _, cx| {
                shell.run_notification_action(&action, cx);
            }))
    });
    // A question a workflow waits on is answered where it is asked. The item
    // holds its name and nothing to press, so the open question is looked for.
    let question = shell
        .state
        .workflow_runs
        .questions
        .iter()
        .find(|question| {
            item.kind == NotificationKind::Workflow
                && workflow_question_key(&question.key()) == item.key
        })
        .cloned()
        .map(|question| {
            design::button(
                gpui_kit::SharedString::from(format!("notification-action-{index}")),
                "Open the question",
                cx,
            )
            .outline()
            .small()
            .accessibility_label(format!("Open the question: {}", item.title))
            .on_click(cx.listener(move |shell, _, _, cx| {
                shell.set_notifications_open(false, cx);
                shell.open_question(&question, cx);
            }))
        });
    let busy_note = (matches!(item.action, Some(NotificationAction::InstallUpdate { .. }))
        && shell.state.is_generating)
        .then(|| {
            div()
                .sovra_text(TextRole::Caption, cx)
                .text_color(muted)
                .child("A helper is still answering. Restarting stops it.")
        });
    let key = item.key.clone();
    let line = h_flex()
        .id(gpui_kit::SharedString::from(format!(
            "notification-{index}"
        )))
        .test_support()
        .w_full()
        .items_start()
        .gap(t.space.small)
        .p(t.space.small)
        .rounded(t.radius.card)
        .when(!item.read, |row| row.sovra_surface(Surface::Subtle, cx))
        .child(
            div()
                .flex_shrink_0()
                .size(t.layout.icon_medium)
                .rounded(t.radius.pill)
                .flex()
                .items_center()
                .justify_center()
                .bg(t.subtle)
                .border_1()
                .border_color(t.material_border)
                .child(
                    Icon::new(kind_icon(item.kind))
                        .xsmall()
                        .text_color(cx.theme().foreground),
                ),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(t.space.hair)
                .child(
                    h_flex()
                        .w_full()
                        .gap(t.space.snug)
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .sovra_text(TextRole::Body, cx)
                                .font_weight(gpui_kit::FontWeight::MEDIUM)
                                .child(item.title.clone()),
                        )
                        .children((!item.read).then(|| {
                            div()
                                .flex_shrink_0()
                                .size(t.space.snug)
                                .rounded(t.radius.pill)
                                .bg(cx.theme().primary)
                        })),
                )
                .child(
                    div()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(muted)
                        .child(item.body.clone()),
                )
                .child(
                    div()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(meta),
                )
                .children(busy_note)
                .children(
                    action
                        .or(question)
                        .map(|button| div().pt(t.space.hair).child(design::in_sight(button))),
                ),
        )
        .child(
            design::button(
                gpui_kit::SharedString::from(format!("notification-dismiss-{index}")),
                "",
                cx,
            )
            .ghost()
            .xsmall()
            .icon(IconName::Close)
            .tooltip("Dismiss")
            .accessibility_label(format!("Dismiss: {}", item.title))
            .on_click(cx.listener(move |_, _, _, cx| {
                Shell::notification_command(NotificationCommand::Dismiss { key: key.clone() }, cx);
            }))
            .map(design::in_sight),
        );
    // The next item comes to the place of one that is dismissed. Its buttons are
    // others, so a second Enter does not dismiss it as well.
    div()
        .id(gpui_kit::SharedString::from(format!("item {}", item.key)))
        .w_full()
        .child(line)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::TestAppContext;

    #[gpui_kit::test]
    fn only_a_local_click_opens_the_current_external_thread(cx: &mut TestAppContext) {
        use gpui_kit::component::Root;
        use gpui_kit::{AppContext as _, px, size};
        use sovra_core::Event;
        use sovra_core::code::terminal_agents::{Agent, Snapshot};
        use sovra_core::code::{CodeCommand, CodeEvent};
        use sovra_core::notifications::{Derived, Deriver, Inbox};

        let (client, commands, _events) = sovra_runtime::Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut view = None;
        let _window = cx.open_window(size(px(1200.), px(900.)), |window, cx| {
            let shell = cx.new(|cx| Shell::new(0, window, cx));
            view = Some(shell.clone());
            Root::new(shell, window, cx)
        });
        let shell = view.unwrap();
        let event = CodeEvent::TerminalAgents(
            Snapshot {
                agents: vec![Agent {
                    id: "terminal-14-13".into(),
                    project: "/work".into(),
                    folder: "/work/other".into(),
                    activity: Some("Waiting for input".into()),
                    ..Agent::default()
                }],
                ..Snapshot::default()
            }
            .into(),
        );
        let changes = Deriver::default().observe(&Event::Code(event.clone()), Timestamp(1));
        let [Derived::Post(note)] = changes.as_slice() else {
            panic!("expected one notice")
        };
        let action = note.action.as_ref().unwrap();
        cx.update(|cx| {
            cx.set_app_identity("test.sovra", "Sovra");
            crate::system_notices::news(note, cx);
            shell.update(cx, |shell, cx| {
                shell.state.code.board.apply(&event, Timestamp(1));
                crate::remote_control_view::set_remote_input(true, cx);
                shell.run_notification_action(action, cx);
                crate::remote_control_view::set_remote_input(false, cx);
                assert_ne!(shell.state.active_tab, NavTab::Code);
                shell.run_notification_action(action, cx);
                assert_eq!(shell.state.active_tab, NavTab::Code);
            });
        });
        let mut opened = Vec::new();
        while let Ok(command) = commands.try_recv() {
            if let Command::Code(
                CodeCommand::ChooseProject { folder: target }
                | CodeCommand::ViewTerminalSession {
                    agent: Some(target),
                },
            ) = command
            {
                opened.push(target);
            }
        }
        assert_eq!(opened, ["/work", "terminal-14-13"]);
        assert_eq!(cx.delivered_system_notifications().len(), 1);
        let mut pending = vec![note.clone()];
        cx.update(|cx| crate::system_notices::reconcile(&Inbox::default(), &mut pending, cx));
        assert_eq!(pending, []);
        assert_eq!(cx.delivered_system_notifications(), []);
    }

    #[test]
    fn the_bell_says_how_many_are_new() {
        assert_eq!(bell_label(0), "Notifications");
        assert_eq!(bell_label(1), "Notifications, 1 new");
        assert_eq!(bell_label(12), "Notifications, 12 new");
    }
}
