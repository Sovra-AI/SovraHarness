//! Bounded alpha server protocol: verify an access key, then send a fixed stats
//! snapshot only on request. No redirects, cookie sessions or server error bodies.

use sovra_core::models::ModelSecret;
use sovra_core::server::{ServerAddress, ServerIdentity, ServerStats};

const MAX_REPLY_BYTES: usize = 16 * 1024;

/// Safe to show in the interface; never includes a credential or response body.
#[derive(Debug, thiserror::Error)]
pub enum ServerError {
    #[error("The server did not accept this access key. Sign in with a new key.")]
    Unauthorized,
    #[error("{0}")]
    Failed(String),
}

/// A verified server session. Debug hides the access key through [`ModelSecret`].
#[derive(Debug, Clone)]
pub struct ServerSession {
    pub address: ServerAddress,
    pub identity: ServerIdentity,
    pub access_key: ModelSecret,
}

/// Validate before building a header, so malformed secrets produce a useful,
/// safe error and never reach reqwest's diagnostics.
fn validate_key(key: &ModelSecret) -> Result<(), ServerError> {
    if key.0.is_empty() || key.0.len() > 4096 || !key.0.bytes().all(|byte| byte.is_ascii_graphic())
    {
        return Err(ServerError::Failed(
            "Paste the access key supplied by your server.".into(),
        ));
    }
    Ok(())
}

fn client() -> Result<reqwest::Client, ServerError> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(20))
        .connect_timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|_| {
            ServerError::Failed("Could not start the secure connection. Try again.".into())
        })
}

fn network_error() -> ServerError {
    ServerError::Failed(
        "Could not reach the server. Check its address and your connection, then try again.".into(),
    )
}

async fn checked_body(response: reqwest::Response) -> Result<Vec<u8>, ServerError> {
    match response.status().as_u16() {
        200..=299 => {}
        401 | 403 => {
            return Err(ServerError::Unauthorized);
        }
        300..=399 => {
            return Err(ServerError::Failed(
                "The server redirected the request. Check its address before signing in again."
                    .into(),
            ));
        }
        _ => {
            return Err(ServerError::Failed(
                "The server could not finish the request. Try again later.".into(),
            ));
        }
    }
    crate::online_storage::read_capped(response, MAX_REPLY_BYTES)
        .await
        .map_err(|_| ServerError::Failed("The server's reply was interrupted or too large.".into()))
}

/// GET <root>/v1/session with Authorization: Bearer <key>. The server returns
/// `{"display_name":"Sam"}`. Success is never inferred from a local profile.
pub async fn sign_in(
    address: ServerAddress,
    access_key: ModelSecret,
) -> Result<ServerSession, ServerError> {
    validate_key(&access_key)?;
    let response = client()?
        .get(address.session_url())
        .bearer_auth(&access_key.0)
        .send()
        .await
        .map_err(|_| network_error())?;
    let body = checked_body(response).await?;
    let identity: ServerIdentity = serde_json::from_slice(&body).map_err(|_| {
        ServerError::Failed("This server does not support Sovra's alpha sign-in format.".into())
    })?;
    identity.validate().map_err(ServerError::Failed)?;
    Ok(ServerSession {
        address,
        identity,
        access_key,
    })
}

#[derive(serde::Serialize)]
struct StatsRequest<'a> {
    schema_version: u32,
    release_channel: &'static str,
    app_version: &'a str,
    stats: &'a ServerStats,
}

/// POST <root>/v1/stats. The fixed schema cannot contain chat text or plugin data.
/// A caller owns cancellation and must not retry automatically: a lost reply
/// might still mean the server accepted the snapshot.
pub async fn send_stats(
    session: &ServerSession,
    stats: &ServerStats,
    app_version: &str,
) -> Result<(), ServerError> {
    validate_key(&session.access_key)?;
    stats.validate().map_err(ServerError::Failed)?;
    let response = client()?
        .post(session.address.stats_url())
        .bearer_auth(&session.access_key.0)
        .json(&StatsRequest {
            schema_version: 1,
            release_channel: "alpha",
            app_version,
            stats,
        })
        .send()
        .await
        .map_err(|_| network_error())?;
    checked_body(response).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_access_keys_are_rejected_without_echoing_them() {
        for value in ["", "secret\r\nInjected: true", "secret value", "ключ"] {
            let error = validate_key(&ModelSecret(value.into())).expect_err("invalid");
            if !value.is_empty() {
                assert!(!error.to_string().contains(value));
            }
        }
        assert!(validate_key(&ModelSecret("sovra_example-key.123".into())).is_ok());
    }

    #[test]
    fn stats_payload_is_explicitly_alpha_and_contains_only_approved_fields() {
        let stats = ServerStats {
            counters: [("tasks_completed".into(), 2)].into(),
        };
        let payload = serde_json::to_value(StatsRequest {
            schema_version: 1,
            release_channel: "alpha",
            app_version: "0.13.0",
            stats: &stats,
        })
        .expect("serializable");
        assert_eq!(
            payload,
            serde_json::json!({
                "schema_version": 1, "release_channel": "alpha", "app_version": "0.13.0",
                "stats": {"counters": {"tasks_completed": 2}}
            })
        );
    }
}
