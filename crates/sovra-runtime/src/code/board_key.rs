//! Lets a board accept this computer's SSH key, so the Code workspace's **Deploy**
//! (plain `ssh` in batch mode) copies and starts projects without a password. It
//! follows the official Raspberry Pi and `BeagleBoard` guides: use the computer's
//! existing key (create one with `ssh-keygen` only when there is none), record the
//! board the first time it answers as `ssh` does, then add the key once with the
//! board's password, as `ssh-copy-id` does. The rules are in
//! `sovra_core::code::board_access`.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use russh::{ChannelMsg, client, keys::PublicKeyOrCertificate};
use sovra_core::code::board_access::{
    BoardAccess, install_command, split_address, valid_public_key,
};
use sovra_core::models::ModelSecret;

const UNREACHABLE: &str = "Couldn't find your board. Check it's switched on and on the same Wi-Fi or network as this computer (or plugged in by USB), and that the address above is right.";
const IDENTITY_CHANGED: &str = "This board's identity has changed since this computer last saw it, so Sovra stopped. If you reinstalled the board, remove its old entry with `ssh-keygen -R <address>` and try again.";
const NO_SSH: &str = "This computer has no `ssh` program. Install OpenSSH, then try again.";
const STEP: Duration = Duration::from_secs(20);

/// This computer's public key, created with `ssh-keygen` when there is none.
pub(super) async fn public_key(home: &Path) -> Result<String, String> {
    let ssh = home.join(".ssh");
    for name in ["id_ed25519.pub", "id_ecdsa.pub", "id_rsa.pub"] {
        if let Ok(text) = tokio::fs::read_to_string(ssh.join(name)).await
            && valid_public_key(text.trim())
        {
            return Ok(text.trim().to_owned());
        }
    }
    tokio::fs::create_dir_all(&ssh)
        .await
        .map_err(|error| format!("Couldn't create {}: {error}", ssh.display()))?;
    let key = ssh.join("id_ed25519");
    let made = tokio::process::Command::new("ssh-keygen")
        .args(["-t", "ed25519", "-N", "", "-q", "-C", "sovra", "-f"])
        .arg(&key)
        .kill_on_drop(true)
        .status();
    match tokio::time::timeout(STEP, made).await {
        Ok(Ok(status)) if status.success() => {}
        Ok(Err(_)) => return Err(NO_SSH.to_owned()),
        _ => return Err("Couldn't create an SSH key on this computer.".to_owned()),
    }
    let text = tokio::fs::read_to_string(key.with_extension("pub"))
        .await
        .map_err(|_| "Couldn't read the new SSH key.".to_owned())?;
    Ok(text.trim().to_owned())
}

/// What `ssh` says about reaching `address` with this computer's key, exactly as
/// Deploy will connect (batch mode, no password), recording a new board's
/// identity the first time it answers.
pub(super) async fn check(home: &Path, address: &str) -> BoardAccess {
    if let Err(message) = split_address(address) {
        return BoardAccess::Failed(message);
    }
    let key = match public_key(home).await {
        Ok(key) => key,
        Err(message) => return BoardAccess::Failed(message),
    };
    let run = tokio::process::Command::new("ssh")
        .args([
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=8",
            "-o",
            "StrictHostKeyChecking=accept-new",
            "-o",
            "PasswordAuthentication=no",
            address.trim(),
            "true",
        ])
        .kill_on_drop(true)
        .output();
    let output = match tokio::time::timeout(STEP, run).await {
        Ok(Ok(output)) => output,
        Ok(Err(_)) => return BoardAccess::Failed(NO_SSH.to_owned()),
        Err(_) => return BoardAccess::Failed(UNREACHABLE.to_owned()),
    };
    if output.status.success() {
        return BoardAccess::Ready;
    }
    classify(&String::from_utf8_lossy(&output.stderr), key)
}

/// Reads `ssh`'s complaint: a board that answered but refused the key needs it added.
fn classify(stderr: &str, key: String) -> BoardAccess {
    if stderr.contains("IDENTIFICATION HAS CHANGED")
        || stderr.contains("Host key verification failed")
    {
        BoardAccess::Failed(IDENTITY_CHANGED.to_owned())
    } else if stderr.contains("Permission denied") {
        BoardAccess::NeedsKey { public_key: key }
    } else {
        BoardAccess::Failed(UNREACHABLE.to_owned())
    }
}

/// Adds this computer's key to the board with its password, then checks that the
/// key alone now works. The password is used once and never kept.
pub(super) async fn add_key(home: &Path, address: &str, password: &ModelSecret) -> BoardAccess {
    let (user, host) = match split_address(address) {
        Ok(parts) => parts,
        Err(message) => return BoardAccess::Failed(message),
    };
    if password.0.is_empty() || password.0.len() > 256 {
        return BoardAccess::Failed(
            "Enter the board's password (up to 256 characters).".to_owned(),
        );
    }
    let key = match public_key(home).await {
        Ok(key) => key,
        Err(message) => return BoardAccess::Failed(message),
    };
    let Some(command) = install_command(&key) else {
        return BoardAccess::Failed(
            "This computer's SSH key isn't in a form Sovra can add.".to_owned(),
        );
    };
    let added = tokio::time::timeout(STEP, install(user, host, &password.0, &command)).await;
    match added {
        Ok(Ok(())) => check(home, address).await,
        Ok(Err(message)) => BoardAccess::Failed(message),
        Err(_) => BoardAccess::Failed(UNREACHABLE.to_owned()),
    }
}

/// Accepts the board only under the identity `ssh` recorded for it (or records it,
/// as `ssh` does the first time), never a changed one.
struct KnownHost {
    host: String,
    changed: Arc<std::sync::atomic::AtomicBool>,
}

impl client::Handler for KnownHost {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        // known_hosts is a file; read and append it off the async workers.
        let key = key.public_key();
        let host = self.host.clone();
        let known = tokio::task::spawn_blocking(move || {
            match russh::keys::check_known_hosts(&host, 22, &key) {
                Ok(true) => Some(true),
                Ok(false) => {
                    Some(russh::keys::known_hosts::learn_known_hosts(&host, 22, &key).is_ok())
                }
                Err(_) => None,
            }
        })
        .await
        .unwrap_or(Some(false));
        if known.is_none() {
            self.changed
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
        Ok(known.unwrap_or(false))
    }
}

async fn install(user: &str, host: &str, password: &str, command: &str) -> Result<(), String> {
    let changed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let config = Arc::new(client::Config {
        inactivity_timeout: Some(Duration::from_secs(30)),
        ..Default::default()
    });
    let handler = KnownHost {
        host: host.to_owned(),
        changed: Arc::clone(&changed),
    };
    let mut session = match client::connect(config, (host, 22), handler).await {
        Ok(session) => session,
        Err(_) if changed.load(std::sync::atomic::Ordering::Relaxed) => {
            return Err(IDENTITY_CHANGED.to_owned());
        }
        Err(_) => return Err(UNREACHABLE.to_owned()),
    };
    let signed_in = session
        .authenticate_password(user, password)
        .await
        .map_err(|_| UNREACHABLE.to_owned())?;
    if !signed_in.success() {
        return Err(format!(
            "The board didn't accept that username and password ({user}). Check the name before the @ in the address is the username you chose when you prepared the board, and use its password (the guide shows the default)."
        ));
    }
    let mut channel = session
        .channel_open_session()
        .await
        .map_err(|_| UNREACHABLE.to_owned())?;
    channel
        .exec(true, command)
        .await
        .map_err(|_| UNREACHABLE.to_owned())?;
    let mut exit = None;
    while let Some(message) = channel.wait().await {
        if let ChannelMsg::ExitStatus { exit_status } = message {
            exit = Some(exit_status);
        }
    }
    let _ = session
        .disconnect(russh::Disconnect::ByApplication, "", "en")
        .await;
    match exit {
        Some(0) => Ok(()),
        _ => Err(
            "The board couldn't save the key. Check there is free space on it, then try again."
                .to_owned(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::{BoardAccess, classify, public_key};

    #[test]
    fn ssh_complaints_become_plain_states() {
        assert_eq!(
            classify(
                "debian@beaglebone.local: Permission denied (publickey,password).",
                "ssh-ed25519 AAAA k".into()
            ),
            BoardAccess::NeedsKey {
                public_key: "ssh-ed25519 AAAA k".into()
            }
        );
        assert!(matches!(
            classify("WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!", String::new()),
            BoardAccess::Failed(message) if message.contains("identity has changed")
        ));
        assert!(matches!(
            classify("ssh: Could not resolve hostname raspberrypi.local", String::new()),
            BoardAccess::Failed(message) if message.contains("Couldn't find your board")
        ));
    }

    #[tokio::test]
    async fn an_existing_key_is_used_as_it_is() {
        let home = tempfile::tempdir().expect("home");
        std::fs::create_dir_all(home.path().join(".ssh")).expect("ssh dir");
        std::fs::write(
            home.path().join(".ssh/id_ed25519.pub"),
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGq8 me@laptop\n",
        )
        .expect("key");
        assert_eq!(
            public_key(home.path()).await,
            Ok("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGq8 me@laptop".to_owned())
        );
    }
}
