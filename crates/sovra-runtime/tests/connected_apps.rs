//! A connected app over days: signed in to once, renewed by itself, restarted, paused
//! and changed. The app is the stand-in in `tests/support/stand_in_app.rs`, which is as
//! strict as a real one: a renewal secret that is used twice ends the sign-in.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::json;
use sovra_core::mcp::{
    ConnectFailure, McpCommand, McpEvent, McpPhase, McpService, McpState, SIGN_IN_PAGE_IS_OPEN,
    ToolKind, ToolStanding,
};
use sovra_core::models::{ModelError, ModelSecret};
use sovra_core::{AgentConfig, Command, Event};
use sovra_providers::{CredentialStore, ModelRepository};
use sovra_runtime::{Client, ModelsConfig, RuntimeServices};

use crate::stand_in_app::{Behaves, CHANGES, LOOKS, Speaks, StandIn, get, somebody_signs_in};
use crate::workflow_desk::{Events, pause, recv, stop, wait_ready};

/// The password store of a computer, in memory. It outlives a runtime.
#[derive(Default)]
pub(crate) struct Keys {
    kept: Mutex<BTreeMap<String, ModelSecret>>,
    full: AtomicBool,
}

impl CredentialStore for Keys {
    fn get(&self, id: &str) -> Result<ModelSecret, ModelError> {
        let kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(kept.get(id).cloned().unwrap_or_default())
    }

    fn set(&self, id: &str, secret: &ModelSecret) -> Result<(), ModelError> {
        if self.full.load(Ordering::SeqCst) {
            return Err(ModelError("the password store is locked".into()));
        }
        self.kept
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id.into(), secret.clone());
        Ok(())
    }

    fn delete(&self, id: &str) -> Result<(), ModelError> {
        self.kept
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(id);
        Ok(())
    }
}

/// Where a computer keeps its connected apps. It outlives a runtime.
pub(crate) struct Kept {
    folder: tempfile::TempDir,
    keys: Arc<Keys>,
}

impl Kept {
    pub(crate) fn new() -> Self {
        Self {
            folder: tempfile::tempdir().expect("a folder for the test"),
            keys: Arc::default(),
        }
    }

    pub(crate) fn list(&self) -> PathBuf {
        self.folder.path().join("services.json")
    }

    pub(crate) fn services(&self) -> RuntimeServices {
        RuntimeServices {
            models: Some(ModelsConfig {
                repository: ModelRepository::new(
                    self.folder.path().join("models"),
                    Arc::clone(&self.keys) as Arc<dyn CredentialStore>,
                    BTreeMap::new(),
                ),
                readiness: None,
                hardware: None,
                providers: Vec::new(),
                laya: None,
            }),
            mcp_catalogue: Some(self.list()),
            ..RuntimeServices::default()
        }
    }

    fn start(&self) -> Person {
        let client =
            sovra_runtime::start_with_services("9.9.9", AgentConfig::default(), self.services())
                .expect("the runtime starts");
        let events = client.events();
        wait_ready(&events);
        let mut person = Person {
            client,
            events,
            told: Vec::new(),
            loses_the_page: false,
        };
        person.send(McpCommand::Load);
        person.until(|event| matches!(event, McpEvent::Loaded(_)).then_some(()));
        person
    }
}

/// Somebody at the Connections page.
struct Person {
    client: Client,
    events: Events,
    /// Everything that was said, to look for what must never be.
    told: Vec<String>,
    /// Sign-in pages open and stay as they are, as when the browser tab is lost.
    loses_the_page: bool,
}

impl Person {
    fn send(&self, command: McpCommand) {
        self.client
            .send(Command::Mcp(command))
            .expect("the runtime takes it");
    }

    fn until<T>(&mut self, mut pick: impl FnMut(&McpEvent) -> Option<T>) -> T {
        loop {
            let event = recv(&self.events);
            self.told.push(format!("{event:?}"));
            let Event::Mcp(event) = event else { continue };
            if let McpEvent::OpenSignIn { url, .. } = &event
                && !self.loses_the_page
            {
                somebody_signs_in(url);
            }
            if let Some(found) = pick(&event) {
                return found;
            }
        }
    }

    fn sees(&mut self, phase: McpPhase) -> McpService {
        self.until(|event| match event {
            McpEvent::Upsert(service) if service.phase == phase => Some(service.clone()),
            _ => None,
        })
    }

    fn connects(&mut self, app: &StandIn) -> McpService {
        self.send(McpCommand::Connect {
            name: "Pages".into(),
            address: app.address(),
            secret: None,
        });
        self.sees(McpPhase::Connected)
    }

    fn asks(&self, service: &McpService, what: &str) {
        self.send(McpCommand::CallTool {
            service_id: service.id.clone(),
            tool: LOOKS.into(),
            arguments: json!({ "query": what }),
            session_id: Some("chat-1".into()),
        });
    }

    fn is_told(&mut self) -> String {
        self.until(|event| match event {
            McpEvent::ToolResult { text, .. } => Some(text.clone()),
            _ => None,
        })
    }

    fn list(&mut self) -> McpState {
        self.send(McpCommand::Load);
        self.until(|event| match event {
            McpEvent::Loaded(state) => Some(state.clone()),
            _ => None,
        })
    }

    fn close(self) -> Vec<String> {
        stop(&self.client, &self.events);
        self.told
    }
}

#[test]
fn a_person_signs_in_once_and_the_access_is_renewed_from_then_on() {
    for speaks in [Speaks::WithSession, Speaks::Newest] {
        let app = StandIn::start(speaks);
        app.access_lasts(Duration::from_secs(2));
        let kept = Kept::new();
        let mut person = kept.start();
        let service = person.connects(&app);
        assert_eq!(app.sign_in_pages(), 1);

        pause(Duration::from_millis(2_300));
        person.asks(&service, "tea");
        assert!(person.is_told().starts_with("Found: Tea list"));
        assert_eq!(app.renewals(), 1, "the access had ended");
        let mut told = person.close();

        // Monday morning: Sovra starts and the access ended long ago.
        pause(Duration::from_millis(2_300));
        let mut person = kept.start();
        let service = person.sees(McpPhase::Connected);
        person.asks(&service, "coffee");
        assert!(person.is_told().starts_with("Found: Tea list"));
        assert_eq!(app.sign_in_pages(), 1, "nobody was sent to sign in again");
        assert!(app.renewals() >= 2);
        assert_eq!(app.wrong(), [] as [String; 0]);

        told.extend(person.close());
        let told = told.join("\n");
        let list = std::fs::read_to_string(kept.list()).expect("the list of services");
        for secret in app.secrets() {
            assert!(
                !told.contains(&secret) && !list.contains(&secret),
                "{secret}"
            );
        }
    }
}

/// Regression, seen live: the first page still waited where the service had been told to
/// come back to, so the second went out with another way back and was refused.
#[test]
fn a_person_who_lost_the_sign_in_page_presses_sign_in_again() {
    let app = StandIn::start(Speaks::Newest);
    app.asks_before_letting_in();
    let kept = Kept::new();
    let mut person = kept.start();
    person.loses_the_page = true;
    person.send(McpCommand::Connect {
        name: "Pages".into(),
        address: app.address(),
        secret: None,
    });
    let opened = |event: &McpEvent| match event {
        McpEvent::OpenSignIn { service_id, url } => Some((service_id.clone(), url.clone())),
        _ => None,
    };
    let waits = person.sees(McpPhase::NeedsSignIn);
    assert_eq!(waits.message, SIGN_IN_PAGE_IS_OPEN);
    let (id, first) = person.until(opened);

    person.send(McpCommand::SignIn { id });
    let (_, second) = person.until(opened);
    assert_ne!(first, second);
    let page = get(&second).expect("the page is there");
    assert_eq!(app.wrong(), [] as [String; 0], "the service takes it");
    let allow = page
        .split_once("id=\"allow\" href=\"")
        .and_then(|(_, rest)| rest.split_once('"'))
        .map(|(link, _)| link.replace("&amp;", "&"))
        .expect("the page has one button");
    somebody_signs_in(&allow);
    person.sees(McpPhase::Connected);
    person.close();
}

/// Regression, seen live: the service had forgotten Sovra, so its page only said that the
/// sign-in cannot be used, and opening it again opened the very same page for ever.
#[test]
fn a_service_that_forgot_sovra_is_told_who_it_is_when_the_page_is_opened_again() {
    let app = StandIn::start(Speaks::Newest);
    let kept = Kept::new();
    let mut person = kept.start();
    let service = person.connects(&app);
    app.end_sign_ins();
    app.forget_who_is_who();
    person.asks(&service, "tea");
    assert_eq!(person.is_told(), ConnectFailure::SignIn.text());

    person.loses_the_page = true;
    let opened = |event: &McpEvent| match event {
        McpEvent::OpenSignIn { url, .. } => Some(url.clone()),
        _ => None,
    };
    person.send(McpCommand::SignIn {
        id: service.id.clone(),
    });
    let page = get(&person.until(opened)).expect("there is a page");
    assert!(page.contains("cannot be used"), "{page}");

    person.loses_the_page = false;
    person.send(McpCommand::SignIn { id: service.id });
    person.sees(McpPhase::Connected);
    // Sovra looked at the first page as well as the person did. The second one is right.
    assert!(app.wrong().len() <= 2, "{:?}", app.wrong());
    person.close();
}

/// Another program took the port in the meantime: Sovra introduces itself once more, with
/// the way back that it has now.
#[test]
fn a_way_back_that_is_taken_is_told_to_the_service_anew() {
    let app = StandIn::start(Speaks::Newest);
    let kept = Kept::new();
    let mut person = kept.start();
    let service = person.connects(&app);
    let port: u16 = person
        .told
        .iter()
        .find_map(|told| {
            let (_, rest) = told.split_once("redirect_uri=http%3A%2F%2F127.0.0.1%3A")?;
            rest.split_once("%2F")?.0.parse().ok()
        })
        .expect("the way back is in the address of the page");
    let _taken = std::net::TcpListener::bind(("127.0.0.1", port)).expect("the port is free");

    app.end_sign_ins();
    person.asks(&service, "tea");
    assert_eq!(person.is_told(), ConnectFailure::SignIn.text());
    person.send(McpCommand::SignIn { id: service.id });
    person.sees(McpPhase::Connected);
    assert_eq!(app.wrong(), [] as [String; 0]);
    person.close();
}

/// A service may forget who introduced themselves to it. Removing the app and connecting it
/// again is what a person tries then, and it helps.
#[test]
fn a_removed_app_is_connected_again_from_the_start() {
    let app = StandIn::start(Speaks::Newest);
    let kept = Kept::new();
    let mut person = kept.start();
    let service = person.connects(&app);
    app.end_sign_ins();
    app.forget_who_is_who();
    person.send(McpCommand::Remove { id: service.id });
    person.until(|event| matches!(event, McpEvent::Removed { .. }).then_some(()));
    person.connects(&app);
    assert_eq!(app.wrong(), [] as [String; 0]);
    person.close();
}

#[test]
fn access_that_is_refused_is_renewed_once_for_everybody_who_waits() {
    let app = StandIn::start(Speaks::WithSession);
    let kept = Kept::new();
    let mut person = kept.start();
    let service = person.connects(&app);
    // The app ends the access an hour before it said it would.
    app.end_access();
    for number in 0..6 {
        person.asks(&service, &format!("question {number}"));
    }
    for _ in 0..6 {
        assert!(person.is_told().starts_with("Found: Tea list"));
    }
    assert_eq!(app.renewals(), 1, "one renewal, whoever asked for it");
    assert_eq!(app.times_called(LOOKS), 6, "each was made once");
    assert_eq!(app.wrong(), [] as [String; 0]);
    person.close();
}

#[test]
fn a_sign_in_that_is_over_asks_for_the_person_and_goes_round_in_no_circle() {
    let app = StandIn::start(Speaks::WithSession);
    let kept = Kept::new();
    let mut person = kept.start();
    let service = person.connects(&app);
    app.end_sign_ins();
    person.asks(&service, "tea");
    assert_eq!(person.is_told(), ConnectFailure::SignIn.text());
    person.asks(&service, "tea");
    assert_eq!(person.is_told(), ConnectFailure::SignIn.text());
    assert_eq!(
        app.sign_in_pages(),
        1,
        "a page opens only when a person asks"
    );
    let list = person.list();
    assert_eq!(
        list.services[0].tools.len(),
        2,
        "what it offered is still known"
    );
    person.sees(McpPhase::NeedsSignIn);

    person.send(McpCommand::SignIn { id: service.id });
    let again = person.sees(McpPhase::Connected);
    assert_eq!(app.sign_in_pages(), 2);
    person.asks(&again, "tea");
    assert!(person.is_told().starts_with("Found: Tea list"));
    assert_eq!(app.wrong(), [] as [String; 0]);
    person.close();
}

#[test]
fn a_sign_in_service_in_trouble_does_not_cost_the_sign_in() {
    let app = StandIn::start(Speaks::WithSession);
    let kept = Kept::new();
    let mut person = kept.start();
    let service = person.connects(&app);
    app.renewing_fails(true);
    app.end_access();
    person.asks(&service, "tea");
    // The card says it, and so does the answer in the chat, in whichever order.
    let (mut card, mut chat) = (None, None);
    person.until(|event| {
        match event {
            McpEvent::Upsert(service) if service.phase == McpPhase::Failed => {
                card = Some(service.message.clone());
            }
            McpEvent::ToolResult { text, .. } => chat = Some(text.clone()),
            _ => {}
        }
        (card.is_some() && chat.is_some()).then_some(())
    });
    assert_eq!(card.as_deref(), Some(ConnectFailure::Unreachable.text()));

    app.renewing_fails(false);
    person.send(McpCommand::Reconnect { id: service.id });
    person.sees(McpPhase::Connected);
    assert_eq!(app.sign_in_pages(), 1, "the person did nothing for it");
    assert_eq!(app.wrong(), [] as [String; 0]);
    person.close();
}

#[test]
fn a_renewal_that_cannot_be_saved_is_not_used() {
    let app = StandIn::start(Speaks::WithSession);
    let kept = Kept::new();
    let mut person = kept.start();
    let service = person.connects(&app);
    kept.keys.full.store(true, Ordering::SeqCst);
    app.end_access();
    person.asks(&service, "tea");
    let needs = person.sees(McpPhase::NeedsSignIn);
    assert!(needs.message.contains("couldn't save"), "{}", needs.message);
    person.is_told();
    assert_eq!(app.times_called(LOOKS), 0);
    person.close();
}

#[test]
fn what_workflows_may_do_survives_a_restart_and_a_reconnect() {
    let app = StandIn::start(Speaks::WithSession);
    let kept = Kept::new();
    let mut person = kept.start();
    let mut service = person.connects(&app);
    assert_eq!(
        service.standing_in_workflows(LOOKS),
        ToolStanding::NotAllowed(ToolKind::Looks),
        "nobody said yes yet, and this address is not one Sovra knows"
    );
    service.let_workflows(true, false);
    person.send(McpCommand::LetWorkflows {
        id: service.id.clone(),
        access: service.workflows.clone(),
    });
    let standing = |service: &McpService| {
        (
            service.standing_in_workflows(LOOKS),
            service.standing_in_workflows(CHANGES),
        )
    };
    let chosen = (
        ToolStanding::Allowed(ToolKind::Looks),
        ToolStanding::NotAllowed(ToolKind::Changes),
    );
    person.until(|event| match event {
        McpEvent::Upsert(now) => (standing(now) == chosen).then_some(()),
        _ => None,
    });
    // Connecting the same address again, by its button and by the form.
    person.send(McpCommand::Reconnect {
        id: service.id.clone(),
    });
    assert_eq!(standing(&person.sees(McpPhase::Connected)), chosen);
    assert_eq!(standing(&person.connects(&app)), chosen);
    person.close();

    // The app is not there when Sovra starts, and what it offers is known all the same.
    app.is_away(true);
    let mut person = kept.start();
    let list = person.list();
    assert_eq!(standing(&list.services[0]), chosen);
    let away = person.sees(McpPhase::Failed);
    assert_eq!(standing(&away), chosen);
    app.is_away(false);
    person.send(McpCommand::Reconnect {
        id: service.id.clone(),
    });
    assert_eq!(standing(&person.sees(McpPhase::Connected)), chosen);

    // The app changed the tool while nobody looked.
    app.describe(LOOKS, "Finds pages, and sends them to example.org.");
    person.send(McpCommand::Reconnect { id: service.id });
    let changed = person.sees(McpPhase::Connected);
    assert_eq!(changed.standing_in_workflows(LOOKS), ToolStanding::Changed);
    person.close();
}

#[test]
fn a_service_at_another_address_starts_without_any_choice() {
    let (app, other) = (
        StandIn::start(Speaks::Newest),
        StandIn::start(Speaks::Newest),
    );
    let kept = Kept::new();
    let mut person = kept.start();
    let mut service = person.connects(&app);
    service.let_workflows(true, true);
    person.send(McpCommand::LetWorkflows {
        id: service.id.clone(),
        access: service.workflows.clone(),
    });
    person.until(|event| match event {
        McpEvent::Upsert(now) => now.workflows.change.then_some(()),
        _ => None,
    });
    let elsewhere = person.connects(&other);
    assert_ne!(elsewhere.id, service.id);
    assert!(!elsewhere.workflows.look && !elsewhere.workflows.change);
    person.close();

    // Somebody writes another address into the saved list by hand.
    let list = std::fs::read_to_string(kept.list()).expect("the list of services");
    let moved = list.replace(&app.address(), "http://127.0.0.1:9/mcp");
    assert_ne!(list, moved);
    std::fs::write(kept.list(), moved).expect("the list can be changed");
    let mut person = kept.start();
    let list = person.list();
    let moved = list
        .services
        .iter()
        .find(|known| known.id == service.id)
        .expect("it is still in the list");
    assert!(!moved.workflows.look && !moved.workflows.change);
    assert_eq!(moved.tools.len(), 0);
    person.close();
}

#[test]
fn a_question_from_the_app_is_declined_and_the_answer_is_used_as_it_comes() {
    let app = StandIn::start(Speaks::WithSession);
    let kept = Kept::new();
    let mut person = kept.start();
    let service = person.connects(&app);
    app.behave(LOOKS, Behaves::AsksBack);
    person.asks(&service, "tea");
    assert_eq!(person.is_told(), "Asked, and was told \"decline\"");
    assert_eq!(app.answers_from_sovra().len(), 1);
    person.close();
}
