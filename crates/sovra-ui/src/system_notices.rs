//! The computer's own notifications, with or without a window.
//!
//! The one place that posts them and hears their clicks. They carry words and nothing
//! to press: a click opens Sovra where the matter is, and the person decides there.
//! Nothing is ever allowed, answered or stopped from a notice.

use std::collections::VecDeque;

use gpui_kit::{App, Global, SharedString, SystemNotification, SystemNotificationResponse};
use sovra_core::notifications::{EXTERNAL_PREFIX, Inbox, Notification, NotificationAction};

use crate::window_host;

/// The notice about Sovra itself; a click only opens the window.
pub(crate) const SOVRA: &str = "sovra";
/// In front of an inbox item's key, so no item can be taken for [`SOVRA`].
const NEWS: &str = "news:";
/// Clicks on older ones still open the list.
const MAX_REMEMBERED: usize = 100;

/// Where a click on each recent notice leads.
#[derive(Default)]
struct Notices(VecDeque<(String, Option<NotificationAction>)>);

impl Global for Notices {}

pub(crate) fn init(cx: &mut App) {
    cx.set_global(Notices::default());
    // GPUI keeps one handler. This takes the component library's, whose own system
    // toasts need an open window; Sovra does not use them.
    cx.on_system_notification_response(|response, cx| clicked(&response, cx));
}

/// A request can be answered in the CLI while its notice is still on screen,
/// or even before the UI finishes processing the batch that announced it.
pub(crate) fn reconcile(inbox: &Inbox, alerts: &mut Vec<Notification>, cx: &mut App) {
    alerts.retain(|alert| {
        !alert.is_external_agent()
            || inbox
                .get(&alert.key)
                .is_some_and(|note| !note.read && note.at == alert.at)
    });
    if !cx.has_global::<Notices>() {
        return;
    }
    let mut withdrawn = Vec::new();
    cx.global_mut::<Notices>().0.retain(|(key, action)| {
        let external = matches!(action, Some(NotificationAction::OpenAgent {session_id}) if session_id.starts_with(EXTERNAL_PREFIX));
        let remove = external && inbox.get(key).is_none_or(|note| note.read);
        if remove {
            withdrawn.push(format!("{NEWS}{key}"));
        }
        !remove
    });
    for tag in withdrawn {
        cx.dismiss_system_notification(&tag);
    }
}

/// Fresh important news from the inbox, for a person who is not looking at Sovra.
pub(crate) fn news(notification: &Notification, cx: &mut App) {
    let recent = &mut cx.global_mut::<Notices>().0;
    recent.retain(|(key, _)| *key != notification.key);
    recent.push_back((notification.key.clone(), notification.action.clone()));
    if recent.len() > MAX_REMEMBERED {
        recent.pop_front();
    }
    let tag = format!("{NEWS}{}", notification.key);
    post(&tag, &notification.title, &notification.body, cx);
}

pub(crate) fn post(tag: &str, title: &str, body: &str, cx: &App) {
    cx.show_system_notification(SystemNotification {
        tag: SharedString::from(tag.to_owned()),
        title: SharedString::from(title.to_owned()),
        body: SharedString::from(body.to_owned()),
        actions: Vec::new(),
    });
}

fn clicked(response: &SystemNotificationResponse, cx: &mut App) {
    // Some systems keep a clicked notice in their list.
    cx.dismiss_system_notification(&response.tag);
    if !window_host::show(cx) {
        return;
    }
    let Some(key) = response.tag.strip_prefix(NEWS) else {
        return;
    };
    let action = cx
        .global::<Notices>()
        .0
        .iter()
        .find(|(known, _)| known == key)
        .and_then(|(_, action)| action.clone());
    let Some(shell) = window_host::shell(cx) else {
        return;
    };
    shell.update(cx, |shell, cx| match &action {
        // An agent that needs an answer is one click away, not two.
        Some(NotificationAction::OpenProjectBoard { project }) => {
            shell.open_project_board(project, cx);
        }
        Some(NotificationAction::OpenAgent { session_id }) => {
            shell.open_coding_agent(session_id, cx);
        }
        // The rest is offered in the list, not done: an update restarts Sovra.
        Some(NotificationAction::InstallUpdate { .. } | NotificationAction::OpenSchedules)
        | None => shell.open_notifications(cx),
    });
}
