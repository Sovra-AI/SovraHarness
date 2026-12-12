//! Owned subprocess transport to the authentication runtime shipped with Sovra.
//! The composition root chooses the executable; neither a model nor a plugin
//! workspace can supply a command, arguments, credential path or identity.

use std::{path::Path, process::Stdio, time::Duration};

use async_channel::Sender;
use serde::Deserialize;
use sovra_core::advanced_signin::{SignInProgress, SignInSetup, VerifiedSignIn};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

const MAX_FRAME: usize = 16 * 1024;
const MAX_FRAMES: usize = 8;

#[derive(Deserialize)]
struct Frame {
    version: u32,
    #[serde(flatten)]
    event: HostEvent,
}

#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
enum HostEvent {
    Checking,
    Browser { url: String },
    SignedIn { principal: VerifiedSignIn },
    Failed { message: String },
}

fn parse_frame(bytes: &[u8]) -> Result<HostEvent, String> {
    let frame: Frame = serde_json::from_slice(bytes).map_err(|_| {
        "The sign-in plugin returned an unreadable response. Update Sovra and retry.".to_owned()
    })?;
    if frame.version != 1 {
        return Err("The sign-in plugin needs a matching Sovra update.".into());
    }
    match &frame.event {
        HostEvent::Browser { url } => {
            let url = url::Url::parse(url).map_err(|_| "The sign-in page address is invalid.")?;
            if url.scheme() != "https"
                || url.host_str().is_none()
                || !url.username().is_empty()
                || url.password().is_some()
                || url.fragment().is_some()
            {
                return Err("The sign-in plugin did not provide a secure browser address.".into());
            }
        }
        HostEvent::SignedIn { principal } => {
            if principal.account_id.len() != 64
                || !principal
                    .account_id
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit())
                || principal.display_name.is_empty()
                || principal.display_name.len() > 2048
                || principal.issuer.len() > 2048
                || principal.expires_at <= 0
                || principal
                    .email
                    .as_ref()
                    .is_some_and(|email| email.len() > 2048)
            {
                return Err("The sign-in plugin returned invalid account details.".into());
            }
        }
        HostEvent::Failed { message } => {
            if message.len() > 2048 || message.chars().any(char::is_control) {
                return Err("Sign-in failed. Check the connection details and retry.".into());
            }
        }
        HostEvent::Checking => {}
    }
    Ok(frame.event)
}

async fn receive(
    stdout: &mut tokio::process::ChildStdout,
    progress: &Sender<SignInProgress>,
) -> Result<VerifiedSignIn, String> {
    let mut frames = 0;
    let mut pending = Vec::new();
    let mut buffer = [0_u8; 1024];
    loop {
        let count = stdout
            .read(&mut buffer)
            .await
            .map_err(|_| "The sign-in plugin stopped responding.")?;
        if count == 0 {
            return Err("The sign-in plugin closed before completing sign-in.".into());
        }
        for byte in &buffer[..count] {
            if *byte == b'\n' {
                frames += 1;
                if frames > MAX_FRAMES {
                    return Err("The sign-in plugin sent too many responses.".into());
                }
                match parse_frame(&pending)? {
                    HostEvent::Checking => progress
                        .send(SignInProgress::Checking)
                        .await
                        .map_err(|_| "Sign-in was cancelled.")?,
                    HostEvent::Browser { url } => progress
                        .send(SignInProgress::Browser { url })
                        .await
                        .map_err(|_| "Sign-in was cancelled.")?,
                    HostEvent::SignedIn { principal } => return Ok(principal),
                    HostEvent::Failed { message } => return Err(message),
                }
                pending.clear();
            } else {
                pending.push(*byte);
                if pending.len() > MAX_FRAME {
                    return Err("The sign-in plugin response was too large.".into());
                }
            }
        }
    }
}

pub(crate) async fn login(
    executable: &Path,
    setup: &SignInSetup,
    progress: Sender<SignInProgress>,
    cancel: tokio::sync::oneshot::Receiver<()>,
) -> Result<VerifiedSignIn, String> {
    setup.validate().map_err(str::to_owned)?;
    if !executable.is_absolute() {
        return Err("The bundled sign-in plugin could not be located. Reinstall Sovra.".into());
    }
    let mut child = tokio::process::Command::new(executable)
        .arg("host")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| "The bundled sign-in plugin could not start. Reinstall Sovra.")?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or("The sign-in request channel could not open.")?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or("The sign-in response channel could not open.")?;
    let mut request = serde_json::to_vec(
        &serde_json::json!({"version": 1, "operation": "login", "setup": setup}),
    )
    .map_err(|_| "The connection details could not be prepared.")?;
    if request.len() >= MAX_FRAME {
        return Err("The connection details are too long.".into());
    }
    request.push(b'\n');
    stdin
        .write_all(&request)
        .await
        .map_err(|_| "The sign-in plugin did not accept the request.")?;
    let result = tokio::select! {
        result = receive(&mut stdout, &progress) => result,
        _ = cancel => Err("Sign-in was cancelled.".into()),
        () = tokio::time::sleep(Duration::from_secs(330)) => Err("Sign-in timed out. Try again.".into()),
    };
    if result.is_err() {
        let _ = stdin.write_all(b"cancel\n").await;
    }
    // Give cancellation a bounded chance to close the listener and discard the
    // attempt before enforcing process cleanup. The host never accepts a late result.
    if tokio::time::timeout(Duration::from_secs(5), child.wait())
        .await
        .is_err()
    {
        let _ = child.kill().await;
        let _ = child.wait().await;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_frames_never_open_local_files_or_insecure_servers() {
        for address in [
            "file:///private/data",
            "http://example.com",
            "https://user:pass@example.com",
            "javascript:alert(1)",
        ] {
            let frame = serde_json::to_vec(
                &serde_json::json!({"version":1,"event":"browser","url":address}),
            )
            .unwrap();
            assert!(parse_frame(&frame).is_err());
        }
        assert!(parse_frame(br#"{"version":1,"event":"browser","url":"https://accounts.google.com/authorize?state=example"}"#).is_ok());
    }

    #[test]
    fn mismatched_protocol_and_arbitrary_identity_fail_closed() {
        assert!(parse_frame(br#"{"version":2,"event":"checking"}"#).is_err());
        assert!(parse_frame(br#"{"version":1,"event":"signed_in","principal":{"account_id":"guest","issuer":"local","display_name":"Fake","email":null,"expires_at":1}}"#).is_err());
    }
}
