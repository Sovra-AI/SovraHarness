//! Owned subprocess transport to the authentication runtime shipped with Sovra.
//! The composition root chooses the executable; neither a model nor a plugin
//! workspace can supply a command, arguments, credential path or identity.

use std::{path::Path, process::Stdio, time::Duration};

use async_channel::Sender;
use serde::Deserialize;
use sovra_core::advanced_signin::{SignInCredentials, SignInProgress, SignInSetup, VerifiedSignIn};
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
    VerificationRequired { method: String },
    Browser { url: String },
    SignedIn { principal: VerifiedSignIn },
    SignedOut { signed_out: bool, message: String },
    SavedSetup { setup: Option<SignInSetup> },
    RecoverySent { message: String },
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
        HostEvent::Failed { message } | HostEvent::RecoverySent { message } => {
            if message.len() > 2048 || message.chars().any(char::is_control) {
                return Err("Sign-in failed. Check the connection details and retry.".into());
            }
        }
        HostEvent::SignedOut {
            signed_out,
            message,
        } => {
            if !signed_out || message.len() > 2048 || message.chars().any(char::is_control) {
                return Err("The sign-in plugin could not confirm sign-out.".into());
            }
        }
        HostEvent::SavedSetup { setup } => {
            if let Some(setup) = setup {
                setup.validate().map_err(str::to_owned)?;
            }
        }
        HostEvent::VerificationRequired { method } => {
            if method != "totp" {
                return Err("This verification method needs a newer Sovra version.".into());
            }
        }
        HostEvent::Checking => {}
    }
    Ok(frame.event)
}

#[derive(Debug)]
pub(crate) enum Outcome {
    SignedIn(VerifiedSignIn),
    SignedOut(String),
    SavedSetup(Option<SignInSetup>),
    RecoverySent(String),
}

#[derive(Clone, Copy, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Operation {
    Login,
    Status,
    Logout,
    Saved,
    Recover,
}

async fn receive(
    stdout: &mut tokio::process::ChildStdout,
    progress: &Sender<SignInProgress>,
) -> Result<Outcome, String> {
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
                    HostEvent::VerificationRequired { .. } => progress
                        .send(SignInProgress::VerificationRequired)
                        .await
                        .map_err(|_| "Sign-in was cancelled.")?,
                    HostEvent::SignedIn { principal } => return Ok(Outcome::SignedIn(principal)),
                    HostEvent::SignedOut { message, .. } => return Ok(Outcome::SignedOut(message)),
                    HostEvent::SavedSetup { setup } => return Ok(Outcome::SavedSetup(setup)),
                    HostEvent::RecoverySent { message } => {
                        return Ok(Outcome::RecoverySent(message));
                    }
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

/// Saved-setup lookup and credential removal require no browser or verification input.
pub(crate) async fn without_input(
    path: &Path,
    setup: Option<&SignInSetup>,
    operation: Operation,
    companion_lock: &tokio::sync::Mutex<()>,
) -> Result<Outcome, String> {
    let (progress, _updates) = async_channel::bounded(MAX_FRAMES);
    let (_keep_open, cancelled) = tokio::sync::oneshot::channel();
    tokio::time::timeout(
        Duration::from_secs(45),
        execute(
            path,
            setup,
            operation,
            None,
            None,
            progress,
            cancelled,
            companion_lock,
        ),
    )
    .await
    .map_err(|_| "The saved sign-in could not be accessed in time. Unlock the credential store and try again.".to_owned())?
}

#[expect(
    clippy::too_many_arguments,
    reason = "companion execution takes setup, operation, optional credentials, channels and serialization lock"
)]
pub(crate) async fn execute(
    executable: &Path,
    setup: Option<&SignInSetup>,
    operation: Operation,
    credentials: Option<&SignInCredentials>,
    verification: Option<async_channel::Receiver<String>>,
    progress: Sender<SignInProgress>,
    mut cancel: tokio::sync::oneshot::Receiver<()>,
    companion_lock: &tokio::sync::Mutex<()>,
) -> Result<Outcome, String> {
    if let Some(setup) = setup {
        setup.validate().map_err(str::to_owned)?;
    }
    if let Some(credentials) = credentials {
        if matches!(operation, Operation::Recover) {
            credentials.validate_email().map_err(str::to_owned)?;
        } else {
            credentials.validate().map_err(str::to_owned)?;
        }
        if !matches!(operation, Operation::Login | Operation::Recover)
            || !setup.is_some_and(|setup| setup.provider.is_project())
        {
            return Err("This operation does not accept an account password.".into());
        }
    }
    if !executable.is_absolute() {
        return Err("The bundled sign-in plugin could not be located. Reinstall Sovra.".into());
    }
    // Serialize companion subprocess teardown/start so cancelling and immediately
    // retrying cannot run two `sovra-auth` instances concurrently on the same profile.
    let _companion_guard = tokio::select! {
        guard = companion_lock.lock() => guard,
        _ = &mut cancel => return Err("Sign-in was cancelled.".into()),
    };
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
    let mut value = serde_json::json!({"version": 1, "operation": operation, "setup": setup});
    if let Some(credentials) = credentials {
        value["credentials"] = if matches!(operation, Operation::Recover) {
            serde_json::json!({"email": credentials.email})
        } else {
            serde_json::to_value(credentials)
                .map_err(|_| "The sign-in details could not be prepared.")?
        };
    }
    let mut request =
        serde_json::to_vec(&value).map_err(|_| "The connection details could not be prepared.")?;
    drop(value);
    if request.len() >= MAX_FRAME {
        return Err("The connection details are too long.".into());
    }
    request.push(b'\n');
    stdin
        .write_all(&request)
        .await
        .map_err(|_| "The sign-in plugin did not accept the request.")?;
    request.fill(0);
    let result = {
        let forward_code = async {
            if let Some(receiver) = verification
                && let Ok(code) = receiver.recv().await
            {
                if code.len() != 6 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
                    return Err("Enter the six-digit code from your authenticator app.".into());
                }
                let mut message =
                    serde_json::to_vec(&serde_json::json!({"operation": "verify", "code": code}))
                        .map_err(|_| "The verification code could not be prepared.")?;
                message.push(b'\n');
                stdin
                    .write_all(&message)
                    .await
                    .map_err(|_| "Verification stopped. Sign in again.")?;
                message.fill(0);
            }
            std::future::pending::<Result<Outcome, String>>().await
        };
        tokio::select! {
            result = receive(&mut stdout, &progress) => result,
            result = forward_code => result,
            _ = cancel => Err("Sign-in was cancelled.".into()),
            () = tokio::time::sleep(Duration::from_secs(330)) => Err("Sign-in timed out. Try again.".into()),
        }
    };
    if result.is_err() {
        let _ = stdin.write_all(b"cancel\n").await;
    }
    // Give cancellation a bounded chance to close the listener and discard the
    // attempt before enforcing process cleanup. The host never accepts a late result.
    match tokio::time::timeout(Duration::from_secs(5), child.wait()).await {
        Ok(Ok(status)) if status.success() => {}
        Ok(_) if result.is_ok() => {
            return Err("The sign-in plugin did not finish successfully. Retry.".into());
        }
        Ok(_) => {}
        Err(_) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            if result.is_ok() {
                return Err("The sign-in plugin did not close correctly. Retry.".into());
            }
        }
    }
    result.and_then(|outcome| {
        let expected = matches!(
            (&operation, &outcome),
            (Operation::Login | Operation::Status, Outcome::SignedIn(_))
                | (Operation::Logout, Outcome::SignedOut(_))
                | (Operation::Saved, Outcome::SavedSetup(_))
                | (Operation::Recover, Outcome::RecoverySent(_))
        );
        if expected {
            Ok(outcome)
        } else {
            Err("The sign-in plugin returned an unexpected response.".into())
        }
    })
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

    #[cfg(unix)]
    fn fixture(script: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        use std::os::unix::fs::PermissionsExt as _;
        let directory = tempfile::tempdir().unwrap();
        let executable = directory.path().join("auth-fixture");
        std::fs::write(
            &executable,
            format!("#!/bin/sh\nIFS= read -r request\n{script}\n"),
        )
        .unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
        (directory, executable)
    }

    #[cfg(unix)]
    fn fixture_setup() -> SignInSetup {
        SignInSetup {
            provider: sovra_core::advanced_signin::SignInProvider::Google,
            client_id: "123-test.apps.googleusercontent.com".into(),
            ..Default::default()
        }
    }

    #[cfg(unix)]
    const VALID_IDENTITY: &str = r#"{"version":1,"event":"signed_in","principal":{"account_id":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","issuer":"https://id.example.com","display_name":"Test account","email":null,"expires_at":3153600000}}"#;

    #[cfg(unix)]
    #[tokio::test]
    async fn a_verified_frame_still_requires_successful_process_completion() {
        for status in [0, 9] {
            let (_directory, executable) =
                fixture(&format!("printf '%s\\n' '{VALID_IDENTITY}'\nexit {status}"));
            let (progress, _events) = async_channel::bounded(8);
            let (_cancel, cancelled) = tokio::sync::oneshot::channel();
            let lock = tokio::sync::Mutex::new(());
            let result = execute(
                &executable,
                Some(&fixture_setup()),
                Operation::Login,
                None,
                None,
                progress,
                cancelled,
                &lock,
            )
            .await;
            if status == 0 {
                assert!(matches!(result, Ok(Outcome::SignedIn(_))));
            } else {
                assert!(result.unwrap_err().contains("did not finish successfully"));
            }
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn unfinished_child_closes_on_cancellation() {
        let (_directory, executable) = fixture("IFS= read -r cancellation\nexit 0");
        let (progress, _events) = async_channel::bounded(8);
        let (cancel, cancelled) = tokio::sync::oneshot::channel();
        cancel.send(()).unwrap();
        let lock = tokio::sync::Mutex::new(());
        let result = execute(
            &executable,
            Some(&fixture_setup()),
            Operation::Login,
            None,
            None,
            progress,
            cancelled,
            &lock,
        )
        .await;
        assert!(result.unwrap_err().contains("cancelled"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn verification_progress_and_private_code_reach_the_owned_child() {
        let script = format!(
            r#"printf '%s\n' '{{"version":1,"event":"verification_required","method":"totp"}}'
IFS= read -r reply
case "$reply" in
  *'"code":"123456"'*) ;;
  *) exit 9 ;;
esac
printf '%s\n' '{VALID_IDENTITY}'
"#
        );
        let (_directory, executable) = fixture(&script);
        let (progress, events) = async_channel::bounded(8);
        let (codes, verification) = async_channel::bounded(1);
        let (_cancel, cancelled) = tokio::sync::oneshot::channel();
        let setup = fixture_setup();
        let lock = tokio::sync::Mutex::new(());
        let operation = execute(
            &executable,
            Some(&setup),
            Operation::Login,
            None,
            Some(verification),
            progress,
            cancelled,
            &lock,
        );
        let input = async {
            assert!(matches!(
                events.recv().await.unwrap(),
                SignInProgress::VerificationRequired
            ));
            codes.send("123456".into()).await.unwrap();
        };
        let (result, ()) = tokio::join!(operation, input);
        assert!(matches!(result, Ok(Outcome::SignedIn(_))));
    }
}
