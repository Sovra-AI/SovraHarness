//! Tracks live built-in connector states and executes allowlisted in-chat
//! setup/install actions for paired phones and remote-control queries.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use sovra_core::{
    Event,
    chrome_helper::ChromeStatus,
    connections::{ConnectionEvent, TelegramStatus, WhatsAppStatus},
    github::{GitHubEvent, GitHubState},
    google::{GoogleEvent, GoogleState},
    microsoft::{MicrosoftEvent, MicrosoftState},
    notebooklm::{NotebookLmEvent, NotebookLmState},
    plugins::{PluginEvent, PluginLibrary},
    skills::{ConnectorId, ConnectorPhase, ConnectorSetup},
    storage::StorageEvent,
};

type InstallFn = Arc<dyn Fn(ConnectorId) -> Result<(), String> + Send + Sync>;

#[derive(Default)]
struct Snapshot {
    chrome: Option<ChromeStatus>,
    google: GoogleState,
    microsoft: MicrosoftState,
    github: GitHubState,
    notebooklm: NotebookLmState,
    plugins: PluginLibrary,
    whatsapp_linked: bool,
    telegram_linked: bool,
    native_voice_ready: bool,
    storage_places: usize,
    installing: BTreeSet<ConnectorId>,
    errors: BTreeMap<ConnectorId, String>,
}

impl Snapshot {
    fn setup(&self, id: ConnectorId, skill: &str) -> ConnectorSetup {
        let installing = self.installing.contains(&id);
        let error = self.errors.get(&id).map(String::as_str);
        let mut setup = match id {
            ConnectorId::Chrome => {
                ConnectorSetup::from_chrome_status(skill, self.chrome.as_ref(), installing, error)
            }
            ConnectorId::Google => ConnectorSetup::from_google_state(skill, &self.google, error),
            ConnectorId::Microsoft => {
                ConnectorSetup::from_microsoft_state(skill, &self.microsoft, error)
            }
            ConnectorId::GitHub => ConnectorSetup::from_github_state(skill, &self.github, error),
            ConnectorId::NotebookLm => {
                ConnectorSetup::from_notebooklm_state(skill, &self.notebooklm, error)
            }
            ConnectorId::Supabase | ConnectorId::RaspberryPi => {
                ConnectorSetup::from_plugin_state(id, skill, &self.plugins, installing, error)
            }
            ConnectorId::Messaging => ConnectorSetup::from_messaging_status(
                skill,
                self.whatsapp_linked,
                self.telegram_linked,
            ),
            ConnectorId::Storage => ConnectorSetup::from_storage(skill, self.storage_places),
            ConnectorId::Voice => ConnectorSetup::from_voice(skill, self.native_voice_ready),
        };
        // Account commands are queued before the provider reports progress.
        if installing && setup.phase == ConnectorPhase::NotConnected {
            setup.phase = ConnectorPhase::Installing;
        }
        setup
    }

    fn all(&self) -> BTreeMap<ConnectorId, ConnectorSetup> {
        ConnectorId::ALL
            .into_iter()
            .map(|id| (id, self.setup(id, id.slug())))
            .collect()
    }
}

/// Shared observer and allowlisted trigger for built-in connectors.
#[derive(Clone)]
pub(crate) struct ConnectorHub {
    snapshot: Arc<Mutex<Snapshot>>,
    install: Option<InstallFn>,
}

impl Default for ConnectorHub {
    fn default() -> Self {
        Self {
            snapshot: Arc::new(Mutex::new(Snapshot::default())),
            install: None,
        }
    }
}

impl ConnectorHub {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn with_installer(
        &self,
        install: impl Fn(ConnectorId) -> Result<(), String> + Send + Sync + 'static,
    ) -> Self {
        Self {
            snapshot: Arc::clone(&self.snapshot),
            install: Some(Arc::new(install)),
        }
    }

    pub(crate) fn mark_installing(&self, id: ConnectorId) {
        let mut snap = self
            .snapshot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        snap.installing.insert(id);
        snap.errors.remove(&id);
    }

    pub(crate) fn observe_event(&self, event: &Event) {
        let mut snap = self
            .snapshot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match event {
            Event::Chrome(status) => {
                snap.installing.remove(&ConnectorId::Chrome);
                snap.errors.remove(&ConnectorId::Chrome);
                snap.chrome = Some(status.clone());
            }
            Event::Google(GoogleEvent::Changed(state)) => {
                snap.installing.remove(&ConnectorId::Google);
                snap.errors.remove(&ConnectorId::Google);
                snap.google = state.clone();
            }
            Event::Google(GoogleEvent::Notice(msg)) => {
                if !matches!(snap.google, GoogleState::Connected(_)) {
                    snap.installing.remove(&ConnectorId::Google);
                    snap.errors.insert(ConnectorId::Google, msg.clone());
                }
            }
            Event::Microsoft(MicrosoftEvent::Changed(state)) => {
                snap.installing.remove(&ConnectorId::Microsoft);
                snap.errors.remove(&ConnectorId::Microsoft);
                snap.microsoft = state.clone();
            }
            Event::Microsoft(MicrosoftEvent::Notice(msg)) => {
                if !matches!(snap.microsoft, MicrosoftState::Connected(_)) {
                    snap.installing.remove(&ConnectorId::Microsoft);
                    snap.errors.insert(ConnectorId::Microsoft, msg.clone());
                }
            }
            Event::GitHub(GitHubEvent::Changed { state, .. }) => {
                snap.installing.remove(&ConnectorId::GitHub);
                snap.errors.remove(&ConnectorId::GitHub);
                snap.github = state.clone();
            }
            Event::GitHub(GitHubEvent::Notice(msg)) => {
                if !matches!(snap.github, GitHubState::Connected(_)) {
                    snap.installing.remove(&ConnectorId::GitHub);
                    snap.errors.insert(ConnectorId::GitHub, msg.clone());
                }
            }
            Event::NotebookLm(NotebookLmEvent::Changed(state)) => {
                snap.installing.remove(&ConnectorId::NotebookLm);
                snap.errors.remove(&ConnectorId::NotebookLm);
                snap.notebooklm = state.clone();
            }
            Event::NotebookLm(NotebookLmEvent::Notice(msg)) => {
                if !matches!(snap.notebooklm, NotebookLmState::Connected(_)) {
                    snap.installing.remove(&ConnectorId::NotebookLm);
                    snap.errors.insert(ConnectorId::NotebookLm, msg.clone());
                }
            }
            Event::Plugins(PluginEvent::Loaded(library)) => {
                snap.plugins = library.clone();
                for id in [ConnectorId::Supabase, ConnectorId::RaspberryPi] {
                    if id.official_plugin().is_some_and(|plugin| {
                        plugin
                            .installed_in(library)
                            .is_ok_and(|item| item.is_some())
                    }) {
                        snap.installing.remove(&id);
                        snap.errors.remove(&id);
                    }
                }
            }
            Event::Plugins(PluginEvent::Error(msg)) => {
                for id in [ConnectorId::Supabase, ConnectorId::RaspberryPi] {
                    if snap.installing.remove(&id) {
                        snap.errors.insert(id, msg.clone());
                    }
                }
            }
            Event::Connections(ConnectionEvent::Loaded(state)) => {
                snap.whatsapp_linked = matches!(state.whatsapp, WhatsAppStatus::Connected { .. });
                snap.telegram_linked = matches!(state.telegram, TelegramStatus::Connected { .. });
            }
            Event::Connections(ConnectionEvent::StatusChanged(status)) => {
                snap.whatsapp_linked = matches!(status, WhatsAppStatus::Connected { .. });
            }
            Event::Connections(ConnectionEvent::TelegramStatusChanged(status)) => {
                snap.telegram_linked = matches!(status, TelegramStatus::Connected { .. });
            }
            Event::Voice(sovra_core::voice::VoiceEvent::Changed(state)) => {
                snap.native_voice_ready = state.ready();
            }
            Event::Storage(StorageEvent::Places(places)) => {
                snap.storage_places = places.len();
            }
            _ => {}
        }
    }

    pub(crate) fn status(&self, id: ConnectorId, skill: &str) -> ConnectorSetup {
        let snap = self
            .snapshot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        snap.setup(id, skill)
    }

    pub(crate) fn all(&self) -> BTreeMap<ConnectorId, ConnectorSetup> {
        let snap = self
            .snapshot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        snap.all()
    }

    pub(crate) fn start_install(
        &self,
        id: ConnectorId,
        skill: &str,
    ) -> Result<ConnectorSetup, String> {
        if !id.can_install_in_chat() {
            return Err(format!(
                "{} must be set up on the computer in {}.",
                id.title(),
                id.fallback_label()
            ));
        }
        let Some(install) = &self.install else {
            return Err("Connector installation is unavailable in this session.".to_owned());
        };
        {
            let mut snap = self
                .snapshot
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let current = snap.setup(id, skill);
            // Reserve the connector before releasing the lock. Different skills
            // can request the same setup before the first progress event arrives.
            if current.ready
                || !current.can_install_in_chat
                || current.phase == ConnectorPhase::Installing
                || !snap.installing.insert(id)
            {
                return Ok(current);
            }
            snap.errors.remove(&id);
        }
        if let Err(error) = install(id) {
            let mut snap = self
                .snapshot
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            snap.installing.remove(&id);
            snap.errors.insert(id, error);
            return Ok(snap.setup(id, skill));
        }
        Ok(self.status(id, skill))
    }

    /// Observe outgoing runtime events without modifying any connector actor.
    pub(crate) fn observe_events(
        &self,
        downstream: async_channel::Sender<Event>,
        handle: &tokio::runtime::Handle,
    ) -> async_channel::Sender<Event> {
        let (tx, rx) = async_channel::bounded::<Event>(256);
        let hub = self.clone();
        handle.spawn(async move {
            while let Ok(event) = rx.recv().await {
                hub.observe_event(&event);
                if downstream.send(event).await.is_err() {
                    break;
                }
            }
        });
        tx
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sovra_core::chrome_helper::{ChromeStatus, SetupGap};
    use sovra_core::skills::ConnectorStepState;

    fn tracking_hub() -> (ConnectorHub, Arc<Mutex<Vec<ConnectorId>>>) {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&calls);
        let hub = ConnectorHub::new().with_installer(move |id| {
            seen.lock().unwrap().push(id);
            Ok(())
        });
        (hub, calls)
    }

    #[test]
    fn unrelated_catalog_entries_cannot_make_voice_or_official_plugins_ready() {
        use sovra_core::plugins::{InstalledPlugin, PluginCatalog};

        let hub = ConnectorHub::new();
        let mut entry =
            PluginCatalog::parse(include_bytes!("../../../../examples/plugins/catalog.json"))
                .unwrap()
                .plugins
                .remove(0);
        entry.id = "org.example.essay".into();
        entry.title = "Voice".into();
        let mut library = PluginLibrary::default();
        library.installed.push(InstalledPlugin {
            entry,
            catalog_url: "https://example.org/Sovra-AI/sovra-supabase-extra/catalog.json".into(),
            enabled: true,
            github: None,
        });
        library.validate().unwrap();
        hub.observe_event(&Event::Plugins(PluginEvent::Loaded(library.clone())));
        assert!(!hub.status(ConnectorId::Voice, "dictate").ready);
        let id = ConnectorId::Supabase;
        assert!(!hub.status(id, "start-supabase").ready);
        hub.mark_installing(id);
        hub.observe_event(&Event::Plugins(PluginEvent::Loaded(library)));
        assert_eq!(
            hub.status(id, "start-supabase").phase,
            ConnectorPhase::Installing
        );
    }

    #[test]
    fn native_voice_readiness_reaches_the_skill_list_and_status_queries() {
        use sovra_core::voice::{VoiceEvent, VoiceState};

        let hub = ConnectorHub::new();
        for enabled in [true, false] {
            hub.observe_event(&Event::Voice(VoiceEvent::Changed(VoiceState {
                supported: true,
                installed: true,
                enabled,
                ..VoiceState::default()
            })));
            let status = hub.status(ConnectorId::Voice, "dictate");
            assert_eq!(status.ready, enabled);
            assert_eq!(status.skill, "dictate");
            assert_eq!(hub.all()[&ConnectorId::Voice].ready, enabled);
        }
    }

    #[test]
    fn account_setup_is_pending_until_the_first_provider_event() {
        let (hub, calls) = tracking_hub();
        hub.observe_event(&Event::Google(GoogleEvent::Changed(
            GoogleState::NotConnected,
        )));
        let id = ConnectorId::Google;
        for _ in 0..2 {
            let status = hub.start_install(id, "google-workspace").unwrap();
            assert_eq!(status.phase, ConnectorPhase::Installing);
        }
        assert_eq!(calls.lock().unwrap().as_slice(), &[id]);
    }

    #[test]
    fn shared_plugin_install_is_started_once_and_can_retry_after_failure() {
        let (hub, calls) = tracking_hub();
        let id = ConnectorId::Supabase;
        let first = hub.start_install(id, "start-supabase").unwrap();
        assert_eq!(first.phase, ConnectorPhase::Installing);
        let second = hub.start_install(id, "database-records").unwrap();
        assert_eq!(second.phase, ConnectorPhase::Installing);
        assert_eq!(second.skill, "database-records");
        assert_eq!(calls.lock().unwrap().as_slice(), &[id]);

        hub.observe_event(&Event::Plugins(PluginEvent::Error("Offline".into())));
        assert_eq!(
            hub.status(id, "start-supabase").phase,
            ConnectorPhase::Failed
        );
        let retry = hub.start_install(id, "start-supabase").unwrap();
        assert_eq!(retry.phase, ConnectorPhase::Installing);
        assert_eq!(calls.lock().unwrap().as_slice(), &[id, id]);
    }

    #[test]
    fn tracks_chrome_install_and_refuses_non_installable_connectors() {
        let (hub, called) = tracking_hub();

        assert!(hub.start_install(ConnectorId::Storage, "storage").is_err());
        assert!(called.lock().unwrap().is_empty());

        let started = hub
            .start_install(ConnectorId::Chrome, "browse-the-web")
            .unwrap();
        assert_eq!(started.phase, ConnectorPhase::Installing);
        assert_eq!(started.percent, Some(55));
        assert_eq!(
            hub.start_install(ConnectorId::Chrome, "browse-the-web")
                .unwrap(),
            started
        );
        assert_eq!(called.lock().unwrap().as_slice(), &[ConnectorId::Chrome]);

        hub.observe_event(&Event::Chrome(ChromeStatus {
            gap: SetupGap::Ready,
            screen: String::new(),
            guide: "Chrome is ready.".into(),
        }));
        let ready = hub.status(ConnectorId::Chrome, "browse-the-web");
        assert_eq!(ready.phase, ConnectorPhase::Connected);
        assert!(ready.ready);
        assert_eq!(ready.percent, Some(100));
        assert!(
            ready
                .steps
                .iter()
                .all(|step| step.state == ConnectorStepState::Completed)
        );
    }
}
