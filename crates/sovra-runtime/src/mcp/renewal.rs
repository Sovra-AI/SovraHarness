//! Renewing a sign-in, so that a person signs in once.
//!
//! The rules (when, with what, and what an answer means) are `sovra_core::mcp::Renewal`.
//! Here is the order of things, which matters as much:
//!
//! - One renewal at a time for each service. Most services take a second use of the same
//!   secret as a sign of theft and end the sign-in. Whatever needs the service meanwhile
//!   waits for the one under way.
//! - A renewal is never cut short by a pause, a new connection or Sovra closing: the
//!   service has already made the new secret, and only this computer can keep it.
//! - The new secret is saved before the new access, and both before either is used.
//! - Access that was just renewed and is refused at once is not renewed again. The
//!   person is asked to sign in, so nothing here can go round in circles.
//!
//! No secret is logged or put in an event.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sovra_core::mcp::{
    ConnectFailure, Grant, McpPhase, Renewal, RenewalAnswer, SecretKind, read_renewal_answer,
    secret_storage_id,
};
use tokio::time::Instant;

use super::{Actor, SavedClient, form_body, read_limited, sign_in_client};

/// After a sign-in service could not be asked, how long until it is asked again by itself.
const ASK_AGAIN_AFTER: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 30 });
/// How long Sovra waits at closing for a renewal that is under way.
const LAST_WAIT: Duration = Duration::from_secs(5);

const NOT_KEPT_TEXT: &str = "Sovra couldn't save this sign-in on this computer. Check that the computer's password store works, then sign in again.";

/// What the actor knows about the access of one service, without the access.
#[derive(Debug, Default)]
pub(super) struct AccessNote {
    /// Goes up whenever other access is saved. A call that was refused compares it with
    /// the one it used, and knows whether a newer one is there already.
    pub version: u64,
    renew_at: Option<u64>,
    /// Renewed, and not taken by the service yet.
    pub untried: bool,
    /// The sign-in service could not be asked just now.
    not_before: Option<Instant>,
}

/// A renewal that is under way.
pub(super) struct Renewing {
    task: tokio::task::Id,
    /// The connection waits for it, not only calls.
    pub connect: bool,
}

/// What came back from a renewal, with where it belongs.
pub(super) struct Renewed {
    id: String,
    issuer: String,
    address: String,
    used: Renewal,
    answer: RenewalAnswer,
}

/// Whether access that was refused can be renewed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CanRenew {
    /// It is being renewed now.
    UnderWay,
    /// The sign-in service could not be asked just now, so nobody knows.
    NotNow,
    /// Only the person can sign in again.
    No,
}

pub(super) fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

impl Actor {
    /// Reads what is known about the saved access of a service, for a new connection.
    /// Whether there is something to renew it with.
    pub(super) async fn note_access(&mut self, id: &str) -> bool {
        let kept = self.read_renewal(id).await;
        if let Some(live) = self.live_mut(id) {
            live.access.renew_at = kept.as_ref().and_then(Renewal::renew_at);
            live.access.untried = false;
            live.access.not_before = None;
        }
        kept.is_some()
    }

    async fn read_renewal(&self, id: &str) -> Option<Renewal> {
        let live = self.live(id)?;
        if live.uses_static || live.issuer.is_empty() {
            return None;
        }
        let raw = self
            .read_secret(&live.issuer, &live.service.address, SecretKind::Renewal)
            .await?;
        serde_json::from_str(&raw).ok()
    }

    /// Whether whatever needs this service now has to wait for a renewal, which is
    /// started when the access is about to end.
    pub(super) async fn waits_for_renewal(&mut self, id: &str) -> bool {
        if self.renewing.contains_key(id) {
            return true;
        }
        let due = self.live(id).is_some_and(|live| {
            !live.uses_static && live.access.renew_at.is_some_and(|at| at <= now_secs())
        });
        due && self.renew(id).await == CanRenew::UnderWay
    }

    /// Starts to renew the access of `id`, unless that is under way already.
    pub(super) async fn renew(&mut self, id: &str) -> CanRenew {
        if self.renewing.contains_key(id) {
            return CanRenew::UnderWay;
        }
        let Some(live) = self.live(id) else {
            return CanRenew::No;
        };
        if live.access.untried {
            return CanRenew::No;
        }
        if live.access.not_before.is_some_and(|at| Instant::now() < at) {
            return CanRenew::NotNow;
        }
        let (issuer, address) = (live.issuer.clone(), live.service.address.clone());
        let Some(used) = self.read_renewal(id).await else {
            return CanRenew::No;
        };
        tracing::info!(service_id = %id, "renewing a service's sign-in");
        let (http, service) = (self.http.clone(), id.to_owned());
        let task = self.renewals.spawn_on(
            async move {
                let answer = ask(&http, &issuer, &address, &used).await;
                Renewed {
                    id: service,
                    issuer,
                    address,
                    used,
                    answer,
                }
            },
            &self.handle,
        );
        self.renewing.insert(
            id.to_owned(),
            Renewing {
                task: task.id(),
                connect: false,
            },
        );
        CanRenew::UnderWay
    }

    /// A renewal came back. Its secrets are kept first; then whatever waited goes on.
    pub(super) async fn renewed(&mut self, task: tokio::task::Id, renewed: Renewed) {
        let id = renewed.id.clone();
        // One that was overtaken (the service was removed, or the person signed in
        // again meanwhile) says nothing about the sign-in that is kept now.
        if self.renewing.get(&id).is_none_or(|now| now.task != task) {
            return;
        }
        let connect = self.renewing.remove(&id).is_some_and(|now| now.connect);
        let ended = match self.keep_renewed(&renewed).await {
            Kept::Access(access) => {
                tracing::info!(service_id = %id, "a service's sign-in was renewed");
                if connect && self.is_on(&id) {
                    self.establish(&id, Some(access), true, false);
                    return;
                }
                None
            }
            Kept::Nothing => {
                tracing::warn!(service_id = %id, "a renewed sign-in could not be saved");
                Some(NOT_KEPT_TEXT)
            }
            Kept::Over => {
                tracing::info!(service_id = %id, "a service ended its sign-in");
                Some(ConnectFailure::SignIn.text())
            }
            Kept::AsItWas => {
                tracing::info!(service_id = %id, "a sign-in could not be renewed just now");
                if connect && self.is_on(&id) {
                    // What is kept may still be good for a while.
                    let bearer = self.saved_bearer(&id).await;
                    let authorized = bearer.is_some();
                    self.establish(&id, bearer, authorized, false);
                    return;
                }
                None
            }
        };
        match ended {
            Some(text) if self.is_on(&id) => self.mark(&id, McpPhase::NeedsSignIn, text).await,
            _ => self.go_on(&id).await,
        }
    }

    /// A renewal ended without a word. What waited for it goes on as things are.
    pub(super) async fn renewal_was_lost(&mut self, task: tokio::task::Id) {
        let lost = self
            .renewing
            .iter()
            .find(|(_, now)| now.task == task)
            .map(|(id, now)| (id.clone(), now.connect));
        let Some((id, connect)) = lost else {
            return;
        };
        tracing::warn!(service_id = %id, "renewing a sign-in stopped half way");
        self.renewing.remove(&id);
        if connect && self.is_on(&id) {
            self.fail(&id, ConnectFailure::Unreachable).await;
        } else {
            self.go_on(&id).await;
        }
    }

    fn is_on(&self, id: &str) -> bool {
        self.live(id).is_some_and(|live| live.service.enabled)
    }

    /// Saves what a renewal gave, or removes what is over.
    async fn keep_renewed(&mut self, renewed: &Renewed) -> Kept {
        let (issuer, address) = (&renewed.issuer, &renewed.address);
        match &renewed.answer {
            RenewalAnswer::Renewed(grant) => {
                let next = renewed.used.after_renewal(grant, now_secs());
                // The secret that was used is spent, so the new one gets a second try.
                if !self.keep_grant(issuer, address, grant, Some(&next)).await
                    && !self.keep_grant(issuer, address, grant, Some(&next)).await
                {
                    return Kept::Nothing;
                }
                self.access_changed(&renewed.id, Some(&next), true);
                Kept::Access(grant.access.clone())
            }
            RenewalAnswer::SignInAgain | RenewalAnswer::IntroduceAgain => {
                self.forget_grant(issuer, address).await;
                if renewed.answer == RenewalAnswer::IntroduceAgain {
                    self.forget_client(issuer, &renewed.used.client_id).await;
                }
                self.access_changed(&renewed.id, None, false);
                Kept::Over
            }
            RenewalAnswer::TryLater => {
                if let Some(live) = self.live_mut(&renewed.id) {
                    live.access.not_before = Some(Instant::now() + ASK_AGAIN_AFTER);
                }
                Kept::AsItWas
            }
        }
    }

    /// Saves access with what renews it: that first, so that whatever stops Sovra in
    /// between leaves the newest secret and never a spent one.
    pub(super) async fn keep_grant(
        &mut self,
        issuer: &str,
        address: &str,
        grant: &Grant,
        renewal: Option<&Renewal>,
    ) -> bool {
        match renewal.map(serde_json::to_string) {
            Some(Ok(raw)) => {
                if !self
                    .store_secret(issuer, address, SecretKind::Renewal, &raw)
                    .await
                {
                    return false;
                }
            }
            Some(Err(_)) => return false,
            // One from an earlier sign-in is not this one's.
            None => {
                let old = secret_storage_id(issuer, address, SecretKind::Renewal);
                self.vault.delete(&old).await;
            }
        }
        self.store_secret(issuer, address, SecretKind::Access, &grant.access)
            .await
    }

    /// Other access is saved for `id` now, or none.
    pub(super) fn access_changed(&mut self, id: &str, renewal: Option<&Renewal>, untried: bool) {
        if let Some(live) = self.live_mut(id) {
            live.access = AccessNote {
                version: live.access.version.saturating_add(1),
                renew_at: renewal.and_then(Renewal::renew_at),
                untried,
                not_before: None,
            };
        }
    }

    pub(super) async fn forget_grant(&mut self, issuer: &str, address: &str) {
        for kind in [SecretKind::Access, SecretKind::Renewal] {
            self.vault
                .delete(&secret_storage_id(issuer, address, kind))
                .await;
        }
    }

    /// Forgets how Sovra introduced itself at `issuer`, unless that was done afresh since.
    async fn forget_client(&mut self, issuer: &str, client_id: &str) {
        let saved = self
            .read_secret(issuer, "", SecretKind::Client)
            .await
            .and_then(|raw| serde_json::from_str::<SavedClient>(&raw).ok());
        if saved.is_some_and(|saved| saved.client_id == client_id) {
            self.vault
                .delete(&secret_storage_id(issuer, "", SecretKind::Client))
                .await;
        }
    }

    /// Sovra is closing. What a renewal under way brings is still kept.
    pub(super) async fn finish_renewals(&mut self) {
        let _ = tokio::time::timeout(LAST_WAIT, async {
            while let Some(done) = self.renewals.join_next_with_id().await {
                if let Ok((task, renewed)) = done
                    && self
                        .renewing
                        .get(&renewed.id)
                        .is_some_and(|now| now.task == task)
                {
                    let _ = self.keep_renewed(&renewed).await;
                }
            }
        })
        .await;
    }
}

enum Kept {
    Access(String),
    /// The sign-in service gave new secrets and they could not be saved.
    Nothing,
    /// The sign-in is over.
    Over,
    /// Nothing was decided.
    AsItWas,
}

/// Asks the sign-in service for the next access, at the address the sign-in was finished
/// at and nowhere else.
async fn ask(http: &reqwest::Client, issuer: &str, address: &str, used: &Renewal) -> RenewalAnswer {
    let Some(endpoint) = super::endpoints::check_sign_in_url(&used.token_endpoint, address) else {
        return RenewalAnswer::SignInAgain;
    };
    let Ok(fetch) = sign_in_client(http, address, endpoint.as_str()).await else {
        return RenewalAnswer::TryLater;
    };
    let reply = fetch
        .client
        .post(&fetch.url)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .header("Accept", "application/json")
        .body(form_body(&used.request(address)))
        .send()
        .await;
    let Ok(reply) = reply else {
        return RenewalAnswer::TryLater;
    };
    let status = reply.status().as_u16();
    let Ok(body) = read_limited(reply).await else {
        return RenewalAnswer::TryLater;
    };
    read_renewal_answer(status, &body, issuer)
}
