//! Owns the notification inbox. Every event on its way to the window passes
//! through here first; [`Deriver`] picks out the ones worth telling the person
//! about, so a feature notifies by emitting the events it already emits. The inbox
//! is saved privately, published to the window and readable by paired phones.

use std::path::PathBuf;

use async_channel::{Receiver, Sender};
use sovra_core::code::{CodeEvent, board::AgentBoard};
use sovra_core::group::{GroupEvent, PairingStep};
use sovra_core::notifications::{
    Derived, Deriver, Inbox, Notification, NotificationCommand, NotificationEvent,
    NotificationKind, Posted, Priority, alerts,
};
use sovra_core::{Event, Timestamp};
use tokio::sync::{oneshot, watch};

use crate::private_storage;

const FILE: &str = "inbox.json";
/// A full inbox of long items stays far below this.
const MAX_FILE_BYTES: u64 = 512 * 1024;

pub(crate) struct NotificationsRuntime {
    commands: Sender<NotificationCommand>,
    posts: Sender<Post>,
    inbox: watch::Receiver<Inbox>,
    agents: watch::Receiver<AgentBoard>,
}

/// One notification handed to the inbox from inside the runtime, with the way
/// its sender hears what became of it.
struct Post {
    notification: Notification,
    heard: oneshot::Sender<Posted>,
}

/// Posts a notification that no event stands for, and hears whether the inbox
/// took it. Most features notify by emitting the events they already emit;
/// this is for the few that have a notification and no event, such as a
/// workflow's own **Show a notification** step.
#[derive(Clone)]
pub(crate) struct NotificationPoster {
    posts: Sender<Post>,
}

impl NotificationPoster {
    /// Hands `notification` to the inbox. The answer arrives once the inbox
    /// has taken it in: posting a key again replaces that item, and the same
    /// words again change nothing. `None` means the inbox took nothing in,
    /// because it is stopped or has too much waiting.
    pub(crate) fn post(&self, notification: Notification) -> Option<oneshot::Receiver<Posted>> {
        let (heard, hears) = oneshot::channel();
        self.posts
            .try_send(Post {
                notification,
                heard,
            })
            .ok()
            .map(|()| hears)
    }

    /// A poster whose posts are taken in and never answered, and the end
    /// that holds them: an inbox that has stopped answering.
    #[cfg(test)]
    pub(crate) fn unanswered() -> (Self, Receiver<impl Sized>) {
        let (posts, held) = async_channel::bounded::<Post>(64);
        (Self { posts }, held)
    }
}

impl NotificationsRuntime {
    /// Starts the inbox in front of `downstream`. Returns the sender everything
    /// else emits into. `directory` `None` keeps the inbox for this run only.
    #[cfg(test)]
    pub(crate) fn start(
        directory: Option<PathBuf>,
        downstream: Sender<Event>,
        handle: &tokio::runtime::Handle,
        projects: crate::projects::ProjectGate,
    ) -> (Self, Sender<Event>) {
        Self::start_with_vault(
            directory,
            downstream,
            handle,
            projects,
            sovra_core::SharedVaultCipher::plaintext(),
        )
    }

    pub(crate) fn start_with_vault(
        directory: Option<PathBuf>,
        downstream: Sender<Event>,
        handle: &tokio::runtime::Handle,
        projects: crate::projects::ProjectGate,
        vault: sovra_core::SharedVaultCipher,
    ) -> (Self, Sender<Event>) {
        let (tap, tapped) = async_channel::unbounded::<Event>();
        let (commands, inbox_commands) = async_channel::bounded(64);
        let (posts, inbox_posts) = async_channel::bounded(64);
        let (published, inbox) = watch::channel(Inbox::default());
        let (board, agents) = watch::channel(AgentBoard::default());
        drop(
            handle.spawn(
                Worker {
                    directory,
                    vault,
                    downstream,
                    published,
                    agents: board,
                    inbox: Inbox::default(),
                    unread: false,
                    deriver: Deriver::default(),
                }
                .run(tapped, inbox_commands, inbox_posts, projects),
            ),
        );
        (
            Self {
                commands,
                posts,
                inbox,
                agents,
            },
            tap,
        )
    }

    /// The way to post a notification that no event stands for.
    pub(crate) fn poster(&self) -> NotificationPoster {
        NotificationPoster {
            posts: self.posts.clone(),
        }
    }

    pub(crate) fn send(&self, command: NotificationCommand) {
        if self.commands.try_send(command).is_err() {
            tracing::warn!("notification request dropped: inbox busy or stopped");
        }
    }

    /// The current inbox, for paired phones.
    pub(crate) fn reader(&self) -> watch::Receiver<Inbox> {
        self.inbox.clone()
    }

    /// Every coding agent at a glance, for paired phones.
    pub(crate) fn agents(&self) -> watch::Receiver<AgentBoard> {
        self.agents.clone()
    }
}

struct Worker {
    directory: Option<PathBuf>,
    vault: sovra_core::SharedVaultCipher,
    downstream: Sender<Event>,
    published: watch::Sender<Inbox>,
    agents: watch::Sender<AgentBoard>,
    inbox: Inbox,
    /// The saved list could not be read, because Sovra is locked. `inbox` then holds what
    /// came since, and is not saved over it.
    unread: bool,
    deriver: Deriver,
}

impl Worker {
    async fn run(
        mut self,
        events: Receiver<Event>,
        commands: Receiver<NotificationCommand>,
        posts: Receiver<Post>,
        projects: crate::projects::ProjectGate,
    ) {
        self.read_saved().await;
        // The window starts with an empty list: only a saved one is news. It follows
        // the first event, so it never reaches the window before Ready does.
        let mut saved = !self.inbox.items().is_empty();
        self.published.send_replace(self.inbox.clone());
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(5));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut commands_open = true;
        let mut posts_open = true;
        loop {
            tokio::select! {
                post = posts.recv(), if posts_open => match post {
                    Ok(Post { notification, heard }) => {
                        let now = crate::now();
                        let posted = self.inbox.post(notification.clone(), now);
                        if posted == Posted::Fresh {
                            self.save().await;
                            // The whole list goes out with it, so a saved list
                            // that was still waiting for the first event has
                            // now been shown too.
                            saved = false;
                            let alert = alerts(&notification).then_some(notification);
                            self.publish(alert.into_iter().collect()).await;
                        }
                        // Nobody may be listening any more: they gave up waiting.
                        let _ = heard.send(posted);
                    }
                    Err(_) => posts_open = false,
                },
                _ = tick.tick() => {
                    if let Some(book)=projects.current(){
                        let now=crate::now();
                        let updates=self.inbox.project_reminders(&book,now,&crate::user_zone());
                        if !updates.is_empty(){self.absorb(updates,now).await;}
                    }
                }
                event = events.recv() => {
                    // Every sender is gone: the runtime is stopping.
                    let Ok(event) = event else { break };
                    // That it was unlocked is one of these.
                    if self.unread && !self.vault.is_locked() {
                        self.read_saved().await;
                        saved = true;
                    }
                    let now = crate::now();
                    let mut derived = self.deriver.observe(&event, now);
                    derived.extend(derive_group_notifications(&event, now));
                    // Streamed words change no card a phone lists; everything else may.
                    if matches!(&event, Event::Code(code) if !matches!(code, CodeEvent::Delta { .. })) {
                        // Most events (a line of console output, a token count) change
                        // no card: copy the board and wake its readers only when one did.
                        let board = self.deriver.agents();
                        self.agents.send_if_modified(|shown| {
                            let changed = shown != board;
                            if changed {
                                shown.clone_from(board);
                            }
                            changed
                        });
                    }
                    // Forward first, so the window sees the change before the news of it.
                    if self.downstream.send(event).await.is_err() {
                        break;
                    }
                    if std::mem::take(&mut saved) {
                        self.publish(Vec::new()).await;
                    }
                    if !derived.is_empty() {
                        self.absorb(derived, now).await;
                    }
                }
                command = commands.recv(), if commands_open => match command {
                    Ok(command) => {
                        if self.inbox.apply(&command, crate::now()) {
                            self.save().await;
                            self.publish(Vec::new()).await;
                        }
                    }
                    Err(_) => commands_open = false,
                },
            }
        }
    }

    async fn absorb(&mut self, derived: Vec<Derived>, now: Timestamp) {
        let mut changed = false;
        let mut fresh = Vec::new();
        for item in derived {
            match item {
                Derived::Post(notification) => {
                    if self.inbox.post(notification.clone(), now) == Posted::Fresh {
                        changed = true;
                        if alerts(&notification) {
                            fresh.push(notification);
                        }
                    }
                }
                Derived::Retract(key) => changed |= self.inbox.retract(&key),
                Derived::Read(key) => {
                    changed |= self
                        .inbox
                        .apply(&NotificationCommand::MarkRead { key }, now);
                }
            }
        }
        if changed {
            self.save().await;
            self.publish(fresh).await;
        }
    }

    async fn publish(&self, alerts: Vec<Notification>) {
        self.published.send_replace(self.inbox.clone());
        let _ = self
            .downstream
            .send(Event::Notifications(NotificationEvent::Inbox(
                self.inbox.clone(),
            )))
            .await;
        for alert in alerts {
            tracing::info!(key = %alert.key, "notification");
            let _ = self
                .downstream
                .send(Event::Notifications(NotificationEvent::Alert(alert)))
                .await;
        }
    }

    /// Reads the saved list. What was said while it could not be read comes on top.
    async fn read_saved(&mut self) {
        self.unread = self.directory.is_some() && self.vault.is_locked();
        if self.unread {
            return;
        }
        let now = crate::now();
        let mut inbox = self.load().await;
        inbox.drop_stale_agents();
        inbox.prune(now);
        let since = std::mem::replace(&mut self.inbox, inbox);
        for one in since.items().iter().rev() {
            self.inbox.post(one.clone(), now);
        }
        if !since.items().is_empty() {
            self.save().await;
        }
    }

    async fn load(&self) -> Inbox {
        let Some(directory) = &self.directory else {
            return Inbox::default();
        };
        if !directory.join(FILE).exists() {
            return Inbox::default();
        }
        match private_storage::read_private_vault(
            directory,
            FILE,
            crate::vault::DOMAIN_NOTIFICATIONS,
            &self.vault,
            MAX_FILE_BYTES,
        )
        .await
        {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|error| {
                // A damaged list is not worth stopping for: start empty, keep going.
                tracing::warn!(%error, "saved notifications unreadable; starting empty");
                Inbox::default()
            }),
            Err(error) => {
                tracing::warn!(%error, "saved notifications unreadable; starting empty");
                Inbox::default()
            }
        }
    }

    async fn save(&self) {
        let Some(directory) = self.directory.as_ref().filter(|_| !self.unread) else {
            return;
        };
        if let Err(error) = private_storage::private_directory(directory) {
            tracing::warn!(%error, "notifications folder unavailable");
            return;
        }
        let Ok(bytes) = serde_json::to_vec(&self.inbox) else {
            tracing::warn!("could not encode notifications");
            return;
        };
        if let Err(error) = private_storage::write_private_vault(
            directory,
            FILE,
            crate::vault::DOMAIN_NOTIFICATIONS,
            &self.vault,
            bytes,
        )
        .await
        {
            tracing::warn!(%error, "could not save notifications");
        }
    }
}

fn derive_group_notifications(event: &Event, now: Timestamp) -> Vec<Derived> {
    let Event::Group(group_event) = event else {
        return Vec::new();
    };
    match group_event.as_ref() {
        GroupEvent::Shared {
            group, group_name, ..
        } => vec![Derived::Post(Notification::new(
            format!("group-shared:{}", group.to_hex()),
            NotificationKind::General,
            Priority::Low,
            format!("Shared with {group_name}"),
            "Saved and on its way to the other computers in this group.",
            now,
        ))],
        GroupEvent::ShareFailed {
            request_id,
            problem,
            ..
        } => vec![Derived::Post(Notification::new(
            format!("group-share-failed:{}", request_id.0),
            NotificationKind::General,
            Priority::High,
            "Couldn't share with group",
            problem.message(),
            now,
        ))],
        GroupEvent::Pairing(PairingStep::Admitted { group }) => {
            vec![Derived::Post(Notification::new(
                format!("group-admitted:{}", group.to_hex()),
                NotificationKind::General,
                Priority::Normal,
                "Computer joined your group",
                "A computer was added and is catching up now.",
                now,
            ))]
        }
        GroupEvent::Answers { question, answers } if !answers.is_empty() => {
            vec![Derived::Post(Notification::new(
                format!(
                    "group-answers:{}",
                    sovra_core::group::ContentHash::of(question.as_bytes()).to_hex()
                ),
                NotificationKind::General,
                Priority::Normal,
                "Answers from your group",
                format!(
                    "{} {} answered “{}”.",
                    answers.len(),
                    if answers.len() == 1 {
                        "computer"
                    } else {
                        "computers"
                    },
                    question.chars().take(80).collect::<String>()
                ),
                now,
            ))]
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sovra_core::updates::{UpdateEvent, UpdateState, UpdateStatus};

    fn ready(version: &str) -> Event {
        Event::Updates(UpdateEvent::State(UpdateState {
            current: "0.10.0".into(),
            status: UpdateStatus::Ready {
                version: version.into(),
            },
            last_checked: None,
        }))
    }

    async fn next_inbox(events: &Receiver<Event>) -> Inbox {
        loop {
            let event = tokio::time::timeout(std::time::Duration::from_secs(5), events.recv())
                .await
                .expect("an event arrives")
                .expect("the stream is open");
            if let Event::Notifications(NotificationEvent::Inbox(inbox)) = event {
                return inbox;
            }
        }
    }

    #[tokio::test]
    async fn an_update_is_kept_saved_alerted_once_and_read_back_after_a_restart() {
        let directory = tempfile::tempdir().expect("temp dir");
        let folder = directory.path().join("notifications");
        let (downstream, ui) = async_channel::unbounded();
        let handle = tokio::runtime::Handle::current();
        let (runtime, tap) = NotificationsRuntime::start(
            Some(folder.clone()),
            downstream,
            &handle,
            crate::projects::ProjectGate::default(),
        );
        // An empty saved list is not announced: the window starts empty anyway.

        tap.send(ready("0.11.0")).await.expect("tap open");
        // The original event passes through unchanged, then the inbox, then one alert.
        assert_eq!(ui.recv().await.expect("event"), ready("0.11.0"));
        let inbox = next_inbox(&ui).await;
        assert_eq!(inbox.unread(), 1);
        assert!(matches!(
            ui.recv().await.expect("alert"),
            Event::Notifications(NotificationEvent::Alert(_))
        ));
        // The same news again: forwarded, but no new inbox and no second alert.
        tap.send(ready("0.11.0")).await.expect("tap open");
        tap.send(Event::Pong).await.expect("tap open");
        assert_eq!(ui.recv().await.expect("event"), ready("0.11.0"));
        assert_eq!(ui.recv().await.expect("event"), Event::Pong);
        assert_eq!(runtime.reader().borrow().unread(), 1);

        runtime.send(NotificationCommand::MarkAllRead);
        assert_eq!(next_inbox(&ui).await.unread(), 0);
        drop(tap);
        drop(runtime);
        while ui.recv().await.is_ok() {}

        let (downstream, ui) = async_channel::unbounded();
        let (_runtime, tap) = NotificationsRuntime::start(
            Some(folder),
            downstream,
            &handle,
            crate::projects::ProjectGate::default(),
        );
        tap.send(Event::Pong).await.expect("tap open");
        assert_eq!(
            ui.recv().await.expect("event"),
            Event::Pong,
            "the saved list never comes before the first event"
        );
        let reloaded = next_inbox(&ui).await;
        assert_eq!(reloaded.items().len(), 1);
        assert_eq!(reloaded.unread(), 0);
    }
}
