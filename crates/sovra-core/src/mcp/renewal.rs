//! A sign-in that lasts: when access is renewed, and what the answer means.
//!
//! A service's sign-in gives access for an hour or so, and often a second secret that
//! buys the next hour. Most services give a new one of those at every use and take the
//! old one as a sign of theft, so there is one rule for all of them: one renewal at a
//! time, the new secret saved before the new access is used, and a plain "sign in again"
//! when the sign-in service says that this one is over.
//!
//! The secrets here never appear in `Debug`. Saving and asking are `sovra-runtime`'s.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::authorization_issuer_ok;

/// Access is renewed this long before it ends, so a call never sets off with access
/// that ends on the way.
const RENEW_EARLY_SECS: u64 = 300;

/// What a sign-in service gave: access, and maybe the means to renew it.
#[derive(Clone, PartialEq, Eq)]
pub struct Grant {
    pub access: String,
    pub renew_with: Option<String>,
    /// For how many seconds the access is good, when the service said.
    pub lasts_secs: Option<u64>,
}

impl std::fmt::Debug for Grant {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Grant")
            .field("access", &"…")
            .field("renew_with", &self.renew_with.as_ref().map(|_| "…"))
            .field("lasts_secs", &self.lasts_secs)
            .finish()
    }
}

impl Grant {
    /// Reads a token answer. `None` when it holds no access.
    pub fn read(value: &Value) -> Option<Self> {
        let secret = |name: &str| {
            value
                .get(name)
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
        };
        Some(Self {
            access: secret("access_token")?,
            renew_with: secret("refresh_token"),
            lasts_secs: value.get("expires_in").and_then(|given| {
                given
                    .as_u64()
                    // Some services write the number as text.
                    .or_else(|| given.as_str()?.trim().parse().ok())
            }),
        })
    }
}

/// What is kept beside the access, so that the next one can be asked for: the secret,
/// when to use it, and exactly where and as whom.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Renewal {
    renew_with: String,
    /// Seconds since 1970. `None` when the service did not say how long access lasts:
    /// then it is renewed only once it has been refused.
    #[serde(default)]
    renew_at: Option<u64>,
    /// The address the sign-in was finished at. A renewal goes nowhere else.
    pub token_endpoint: String,
    /// The secret belongs to the app it was given to, so that is kept with it.
    pub client_id: String,
    #[serde(default)]
    client_secret: Option<String>,
}

impl std::fmt::Debug for Renewal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Renewal")
            .field("renew_with", &"…")
            .field("renew_at", &self.renew_at)
            .field("token_endpoint", &self.token_endpoint)
            .field("client_id", &"…")
            .field("client_secret", &self.client_secret.as_ref().map(|_| "…"))
            .finish()
    }
}

impl Renewal {
    /// What to keep after a sign-in. `None` when the service gave nothing to renew with.
    pub fn after_sign_in(
        grant: &Grant,
        token_endpoint: &str,
        client_id: &str,
        client_secret: Option<&str>,
        now_secs: u64,
    ) -> Option<Self> {
        Some(Self {
            renew_with: grant.renew_with.clone()?,
            renew_at: renew_at(grant, now_secs),
            token_endpoint: token_endpoint.to_owned(),
            client_id: client_id.to_owned(),
            client_secret: client_secret.map(str::to_owned),
        })
    }

    /// What to keep after a renewal. A service that gives no new secret means the one
    /// it gave before to be used again.
    #[must_use]
    pub fn after_renewal(&self, grant: &Grant, now_secs: u64) -> Self {
        Self {
            renew_with: grant
                .renew_with
                .clone()
                .unwrap_or_else(|| self.renew_with.clone()),
            renew_at: renew_at(grant, now_secs),
            ..self.clone()
        }
    }

    /// When the access is about to end, in seconds since 1970, when that is known.
    pub const fn renew_at(&self) -> Option<u64> {
        self.renew_at
    }

    /// Whether the access is about to end, or has.
    pub fn is_due(&self, now_secs: u64) -> bool {
        self.renew_at.is_some_and(|at| at <= now_secs)
    }

    /// The fields of the request, `resource` being the service the access is for.
    pub fn request<'a>(&'a self, resource: &'a str) -> Vec<(&'static str, &'a str)> {
        let mut fields = vec![
            ("grant_type", "refresh_token"),
            ("refresh_token", self.renew_with.as_str()),
            ("client_id", self.client_id.as_str()),
            ("resource", resource),
        ];
        if let Some(secret) = self.client_secret.as_deref() {
            fields.push(("client_secret", secret));
        }
        fields
    }
}

fn renew_at(grant: &Grant, now_secs: u64) -> Option<u64> {
    grant.lasts_secs.map(|lasts| {
        // A quarter of a short access, so that it is not renewed at every use.
        let early = RENEW_EARLY_SECS.min(lasts / 4);
        now_secs.saturating_add(lasts - early)
    })
}

/// What a sign-in service answered when it was asked to renew.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenewalAnswer {
    Renewed(Grant),
    /// This sign-in is over. Only the person can make another.
    SignInAgain,
    /// It does not know this copy of Sovra any more either: Sovra introduces itself
    /// again at the next sign-in.
    IntroduceAgain,
    /// Nothing was decided. What is kept may still be good.
    TryLater,
}

/// Reads the answer to a renewal at the sign-in service `issuer`.
pub fn read_renewal_answer(status: u16, body: &str, issuer: &str) -> RenewalAnswer {
    // Busy, slow or broken says nothing about the sign-in, whatever the page says.
    if status == 408 || status == 429 || status >= 500 {
        return RenewalAnswer::TryLater;
    }
    let Ok(value) = serde_json::from_str::<Value>(body) else {
        return RenewalAnswer::TryLater;
    };
    match value.get("error").and_then(Value::as_str) {
        Some("invalid_client" | "unauthorized_client") => return RenewalAnswer::IntroduceAgain,
        Some("temporarily_unavailable" | "slow_down") => return RenewalAnswer::TryLater,
        // Any other named refusal would be the same tomorrow.
        Some(_) => return RenewalAnswer::SignInAgain,
        None => {}
    }
    if !(200..300).contains(&status) {
        return RenewalAnswer::TryLater;
    }
    if !authorization_issuer_ok(issuer, value.get("iss").and_then(Value::as_str)) {
        return RenewalAnswer::SignInAgain;
    }
    Grant::read(&value).map_or(RenewalAnswer::TryLater, RenewalAnswer::Renewed)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const ISSUER: &str = "https://auth.example";

    fn grant(value: &Value) -> Grant {
        Grant::read(value).expect("a grant")
    }

    fn kept(lasts: u64) -> Renewal {
        let signed_in = grant(&json!({
            "access_token": "access-1", "refresh_token": "renew-1", "expires_in": lasts
        }));
        Renewal::after_sign_in(
            &signed_in,
            "https://auth.example/token",
            "app-1",
            None,
            1_000,
        )
        .expect("something to renew with")
    }

    #[test]
    fn access_is_renewed_a_little_before_it_ends() {
        let hour = kept(3_600);
        assert!(!hour.is_due(1_000 + 3_299));
        assert!(hour.is_due(1_000 + 3_300));
        let short = kept(8);
        assert!(!short.is_due(1_000 + 5), "short access is used first");
        assert!(short.is_due(1_000 + 6));
    }

    #[test]
    fn access_that_nobody_gave_an_end_is_renewed_only_once_refused() {
        let signed_in = grant(&json!({ "access_token": "a", "refresh_token": "r" }));
        let kept = Renewal::after_sign_in(&signed_in, "https://auth.example/token", "app", None, 1)
            .expect("something to renew with");
        assert!(!kept.is_due(u64::MAX));
    }

    #[test]
    fn a_sign_in_without_a_way_to_renew_keeps_none() {
        let signed_in = grant(&json!({ "access_token": "a", "expires_in": 60 }));
        assert_eq!(
            Renewal::after_sign_in(&signed_in, "https://auth.example/token", "app", None, 1),
            None
        );
        assert_eq!(Grant::read(&json!({ "refresh_token": "r" })), None);
        assert_eq!(
            grant(&json!({ "access_token": "a", "expires_in": "3600" })).lasts_secs,
            Some(3_600)
        );
    }

    #[test]
    fn the_newest_secret_is_kept_and_an_answer_without_one_keeps_the_last() {
        let first = kept(3_600);
        let second = first.after_renewal(
            &grant(&json!({
                "access_token": "access-2", "refresh_token": "renew-2", "expires_in": 3_600
            })),
            5_000,
        );
        let asked = second.request("https://notes.example/mcp");
        assert!(asked.contains(&("refresh_token", "renew-2")));
        assert!(asked.contains(&("resource", "https://notes.example/mcp")));
        assert!(asked.contains(&("client_id", "app-1")));
        assert!(!second.is_due(5_000));
        let third = second.after_renewal(&grant(&json!({ "access_token": "access-3" })), 9_000);
        assert!(
            third
                .request("https://notes.example/mcp")
                .contains(&("refresh_token", "renew-2"))
        );
    }

    #[test]
    fn what_is_kept_can_be_read_back_and_is_never_shown() {
        let first = kept(3_600);
        let saved = serde_json::to_string(&first).expect("it can be written down");
        assert_eq!(
            serde_json::from_str::<Renewal>(&saved).expect("it can be read"),
            first
        );
        let shown = format!(
            "{first:?} {:?}",
            grant(&json!({ "access_token": "access-1", "refresh_token": "renew-1" }))
        );
        for secret in ["renew-1", "access-1", "app-1"] {
            assert!(!shown.contains(secret), "{shown}");
        }
    }

    #[test]
    fn a_refusal_ends_the_sign_in_and_trouble_on_the_way_does_not() {
        let says = |status, body: Value| read_renewal_answer(status, &body.to_string(), ISSUER);
        assert_eq!(
            says(400, json!({ "error": "invalid_grant" })),
            RenewalAnswer::SignInAgain
        );
        for error in ["invalid_client", "unauthorized_client"] {
            assert_eq!(
                says(401, json!({ "error": error })),
                RenewalAnswer::IntroduceAgain
            );
        }
        for (status, body) in [
            (503, json!({ "error": "invalid_grant" })),
            (429, json!({ "error": "invalid_grant" })),
            (400, json!({ "error": "temporarily_unavailable" })),
            (403, json!({ "message": "Attention required" })),
            (200, json!({ "hello": "hotel wifi" })),
        ] {
            assert_eq!(says(status, body), RenewalAnswer::TryLater);
        }
        assert_eq!(
            read_renewal_answer(200, "<html>sign in to the wifi</html>", ISSUER),
            RenewalAnswer::TryLater
        );
        assert_eq!(
            says(
                200,
                json!({ "access_token": "a", "iss": "https://other.example" })
            ),
            RenewalAnswer::SignInAgain
        );
        assert!(matches!(
            says(200, json!({ "access_token": "a", "iss": ISSUER })),
            RenewalAnswer::Renewed(_)
        ));
    }
}
