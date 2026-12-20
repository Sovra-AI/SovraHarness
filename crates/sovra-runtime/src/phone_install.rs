//! Bounded background release lookup and QR generation for phone installation.

use std::{sync::Arc, time::Duration};

use async_channel::Sender;
use sovra_core::{
    Event,
    github::GitHubConnector,
    phone_install::{PhoneInstallCommand, PhoneInstallEvent, PhoneInstallResult, PhoneLookupError},
};
use tokio::task::JoinSet;

pub(crate) struct PhoneInstaller {
    github: Option<Arc<dyn GitHubConnector>>,
    qr: Option<crate::QrEncoder>,
    events: Sender<Event>,
    lookup: JoinSet<()>,
}

impl PhoneInstaller {
    pub(crate) fn new(
        github: Option<Arc<dyn GitHubConnector>>,
        qr: Option<crate::QrEncoder>,
        events: Sender<Event>,
    ) -> Self {
        Self {
            github,
            qr,
            events,
            lookup: JoinSet::new(),
        }
    }

    pub(crate) async fn handle(&mut self, command: PhoneInstallCommand) {
        self.lookup.shutdown().await;
        let PhoneInstallCommand::Check { request, platform } = command else {
            return;
        };
        let github = self.github.clone();
        let qr = self.qr.clone();
        let events = self.events.clone();
        self.lookup.spawn(async move {
            let result = match github {
                Some(github) => {
                    tokio::time::timeout(Duration::from_secs(12), github.phone_release(platform))
                        .await
                        .unwrap_or(Err(PhoneLookupError::Unavailable))
                }
                None => Err(PhoneLookupError::Unavailable),
            };
            let result = match result {
                Ok(Some(download)) => {
                    let qr = qr.map_or_else(Vec::new, |encode| encode(&download.url));
                    PhoneInstallResult::Ready { download, qr }
                }
                Ok(None) => PhoneInstallResult::Unpublished,
                Err(error) => PhoneInstallResult::Failed(error),
            };
            let _ = events
                .send(Event::PhoneInstall(Box::new(PhoneInstallEvent {
                    request,
                    result,
                })))
                .await;
        });
    }
}
