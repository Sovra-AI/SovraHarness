//! Lets a board accept this computer's SSH key, so the Code workspace's **Deploy**
//! (plain `ssh` in batch mode) copies and starts projects without a password. It
//! follows the official Raspberry Pi and `BeagleBoard` guides: use the computer's
//! existing key (create one with `ssh-keygen` only when there is none), then add
//! the key once with the board's password, as `ssh-copy-id` does. A board this
//! computer has never met is recorded only after the person has seen its
//! fingerprint and said it is theirs, as `ssh` asks on first contact; nothing,
//! least of all the password, is sent to it before that. The rules are in
//! `sovra_core::code::board_access`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use russh::{
    ChannelMsg, client,
    keys::{HashAlg, PublicKeyOrCertificate},
};
use sovra_core::code::board_access::{
    BoardAccess, install_command, split_address, valid_public_key,
};
use sovra_core::models::ModelSecret;

const UNREACHABLE: &str = "Couldn't find your board. Check it's switched on and on the same Wi-Fi or network as this computer (or plugged in by USB), and that the address above is right.";
const IDENTITY_CHANGED: &str = "This board's identity has changed since this computer last saw it, so Sovra stopped. If you reinstalled the board, remove its old entry with `ssh-keygen -R <address>` and try again.";
const KNOWN_BOARDS_UNREADABLE: &str = "Sovra couldn't read this computer's list of boards it has met (the `known_hosts` file in your `.ssh` folder), so it stopped before sending the password. Check that file, then try again.";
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
        // It asks before overwriting a key whose `.pub` half is missing; with
        // nothing to read it gives up at once instead of waiting on a terminal.
        .stdin(std::process::Stdio::null())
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
/// Deploy will connect (batch mode, no password). A board `ssh` has no record of
/// is not recorded: its fingerprint is read and shown for the person to confirm.
pub(super) async fn check(home: &Path, address: &str) -> BoardAccess {
    let host = match split_address(address) {
        Ok((_, host)) => host.to_owned(),
        Err(message) => return BoardAccess::Failed(message),
    };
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
            "StrictHostKeyChecking=yes",
            "-o",
            "PasswordAuthentication=no",
            address.trim(),
            "true",
        ])
        .stdin(std::process::Stdio::null())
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
    match classify(&String::from_utf8_lossy(&output.stderr), key) {
        Some(access) => access,
        // `ssh` has never met this board: ask before anything is recorded.
        None => match tokio::time::timeout(STEP, observe(&host, &Record::system())).await {
            Ok(Ok(Seen::Unknown { fingerprint, .. })) => {
                BoardAccess::ConfirmIdentity { fingerprint }
            }
            // The two programs read the same record; if they disagree, the
            // safe answer is the one that changes nothing.
            Ok(Ok(Seen::Known)) => BoardAccess::Failed(IDENTITY_CHANGED.to_owned()),
            Ok(Err(message)) => BoardAccess::Failed(message),
            Err(_) => BoardAccess::Failed(UNREACHABLE.to_owned()),
        },
    }
}

/// The person confirmed the board whose identity shows as `fingerprint`. It is
/// recorded only if the board still answers with exactly that identity, then
/// the sign-in is checked again.
pub(super) async fn trust(home: &Path, address: &str, fingerprint: &str) -> BoardAccess {
    let host = match split_address(address) {
        Ok((_, host)) => host.to_owned(),
        Err(message) => return BoardAccess::Failed(message),
    };
    match tokio::time::timeout(STEP, admit(&host, fingerprint, &Record::system())).await {
        Ok(Ok(())) => check(home, address).await,
        Ok(Err(access)) => access,
        Err(_) => BoardAccess::Failed(UNREACHABLE.to_owned()),
    }
}

/// Records the board at `host` if it still answers as `fingerprint`; otherwise
/// says where things stand instead.
async fn admit(host: &str, fingerprint: &str, record: &Record) -> Result<(), BoardAccess> {
    match observe(host, record).await {
        Ok(Seen::Known) => Ok(()),
        // Not the board the person looked at: ask again, with this one.
        Ok(Seen::Unknown {
            fingerprint: seen, ..
        }) if seen != fingerprint => Err(BoardAccess::ConfirmIdentity { fingerprint: seen }),
        Ok(Seen::Unknown { key, .. }) => {
            let (record, host) = (record.clone(), host.to_owned());
            let recorded = tokio::task::spawn_blocking(move || record.learn(&host, &key))
                .await
                .unwrap_or(false);
            if recorded {
                Ok(())
            } else {
                Err(BoardAccess::Failed(KNOWN_BOARDS_UNREADABLE.to_owned()))
            }
        }
        Err(message) => Err(BoardAccess::Failed(message)),
    }
}

/// Where the boards this computer has met are recorded, and the port a board
/// answers on. Always `ssh`'s own (`known_hosts`, 22) outside tests.
#[derive(Debug, Clone)]
struct Record {
    path: Option<PathBuf>,
    port: u16,
}

impl Record {
    const fn system() -> Self {
        Self {
            path: None,
            port: 22,
        }
    }

    fn check(&self, host: &str, key: &russh::keys::PublicKey) -> Result<bool, Refusal> {
        judge_known_host(&match &self.path {
            Some(path) => {
                russh::keys::known_hosts::check_known_hosts_path(host, self.port, key, path)
            }
            None => russh::keys::check_known_hosts(host, self.port, key),
        })
    }

    fn learn(&self, host: &str, key: &russh::keys::PublicKey) -> bool {
        match &self.path {
            Some(path) => {
                russh::keys::known_hosts::learn_known_hosts_path(host, self.port, key, path)
            }
            None => russh::keys::known_hosts::learn_known_hosts(host, self.port, key),
        }
        .is_ok()
    }
}

/// What this computer's record says about the board that answers at a name.
enum Seen {
    Known,
    /// Never met: its identity, to show the person and to record on their say-so.
    Unknown {
        fingerprint: String,
        key: russh::keys::PublicKey,
    },
}

/// Looks at the identity a board answers with and hangs up before signing in:
/// nothing is sent to it and nothing is recorded.
struct Observer {
    host: String,
    record: Record,
    seen: Arc<std::sync::Mutex<Option<Result<Seen, Refusal>>>>,
}

impl client::Handler for Observer {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let key = key.public_key();
        let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
        let (host, record, checked) = (self.host.clone(), self.record.clone(), key.clone());
        let judged = tokio::task::spawn_blocking(move || record.check(&host, &checked))
            .await
            .unwrap_or(Err(Refusal::Unreadable));
        *self
            .seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(match judged {
            Ok(true) => Ok(Seen::Known),
            Ok(false) => Ok(Seen::Unknown { fingerprint, key }),
            Err(refusal) => Err(refusal),
        });
        // Always hang up here: this connection only looks.
        Ok(false)
    }
}

async fn observe(host: &str, record: &Record) -> Result<Seen, String> {
    let seen = Arc::new(std::sync::Mutex::new(None));
    let config = Arc::new(client::Config {
        inactivity_timeout: Some(Duration::from_secs(15)),
        ..Default::default()
    });
    let handler = Observer {
        host: host.to_owned(),
        record: record.clone(),
        seen: Arc::clone(&seen),
    };
    // Refusing the key ends the connection, so this is always an error; what
    // matters is what the handler saw before it hung up.
    drop(client::connect(config, (host, record.port), handler).await);
    let seen = seen
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    match seen {
        Some(Ok(seen)) => Ok(seen),
        Some(Err(refusal)) => Err(refusal.text().to_owned()),
        None => Err(UNREACHABLE.to_owned()),
    }
}

/// Reads `ssh`'s complaint: a board that answered but refused the key needs it
/// added. `None` when `ssh` has no record of the board at all.
fn classify(stderr: &str, key: String) -> Option<BoardAccess> {
    Some(if stderr.contains("IDENTIFICATION HAS CHANGED") {
        BoardAccess::Failed(IDENTITY_CHANGED.to_owned())
    } else if stderr.contains("Host key verification failed") {
        return None;
    } else if stderr.contains("Permission denied") {
        BoardAccess::NeedsKey { public_key: key }
    } else {
        BoardAccess::Failed(UNREACHABLE.to_owned())
    })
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
    let record = Record::system();
    let added =
        tokio::time::timeout(STEP, install(user, host, &password.0, &command, &record)).await;
    match added {
        Ok(Ok(())) => check(home, address).await,
        Ok(Err(Refusal::Unknown)) => {
            // Never met, so the password stayed here. Show who answered.
            match tokio::time::timeout(STEP, observe(host, &record)).await {
                Ok(Ok(Seen::Unknown { fingerprint, .. })) => {
                    BoardAccess::ConfirmIdentity { fingerprint }
                }
                Ok(Err(message)) => BoardAccess::Failed(message),
                Ok(Ok(Seen::Known)) | Err(_) => BoardAccess::Failed(UNREACHABLE.to_owned()),
            }
        }
        Ok(Err(refusal)) => BoardAccess::Failed(refusal.text().to_owned()),
        Err(_) => BoardAccess::Failed(UNREACHABLE.to_owned()),
    }
}

/// Accepts the board only under the identity already recorded for it: never a
/// changed one, and never one this computer has not met (the person confirms
/// that first, see [`trust`]).
struct KnownHost {
    host: String,
    record: Record,
    /// Why the board was refused, for the message.
    refused: Arc<std::sync::Mutex<Option<Refusal>>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Refusal {
    /// The board answers with a different identity than the one recorded.
    Changed,
    /// The record of known boards could not be read at all.
    Unreadable,
    /// This computer has never met the board.
    Unknown,
    /// Anything else, already in words for the person.
    Other(String),
}

impl Refusal {
    fn text(&self) -> &str {
        match self {
            Self::Changed => IDENTITY_CHANGED,
            Self::Unreadable => KNOWN_BOARDS_UNREADABLE,
            Self::Unknown => UNREACHABLE,
            Self::Other(message) => message,
        }
    }
}

/// What the recorded identities say about `key`: `Ok(known)`, or why to refuse.
fn judge_known_host(checked: &Result<bool, russh::keys::Error>) -> Result<bool, Refusal> {
    match checked {
        Ok(known) => Ok(*known),
        Err(russh::keys::Error::KeyChanged { .. }) => Err(Refusal::Changed),
        Err(_) => Err(Refusal::Unreadable),
    }
}

impl client::Handler for KnownHost {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        // known_hosts is a file; read and append it off the async workers.
        let key = key.public_key();
        let (host, record) = (self.host.clone(), self.record.clone());
        let known = tokio::task::spawn_blocking(move || match record.check(&host, &key) {
            Ok(true) => Ok(()),
            Ok(false) => Err(Refusal::Unknown),
            Err(refusal) => Err(refusal),
        })
        .await
        .unwrap_or(Err(Refusal::Unreadable));
        match known {
            Ok(()) => Ok(true),
            Err(refusal) => {
                *self
                    .refused
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(refusal);
                Ok(false)
            }
        }
    }
}

async fn install(
    user: &str,
    host: &str,
    password: &str,
    command: &str,
    record: &Record,
) -> Result<(), Refusal> {
    let unreachable = || Refusal::Other(UNREACHABLE.to_owned());
    let refused = Arc::new(std::sync::Mutex::new(None));
    let config = Arc::new(client::Config {
        inactivity_timeout: Some(Duration::from_secs(30)),
        ..Default::default()
    });
    let handler = KnownHost {
        host: host.to_owned(),
        record: record.clone(),
        refused: Arc::clone(&refused),
    };
    let Ok(mut session) = client::connect(config, (host, record.port), handler).await else {
        let refusal = refused
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        return Err(refusal.unwrap_or_else(unreachable));
    };
    let signed_in = session
        .authenticate_password(user, password)
        .await
        .map_err(|_| unreachable())?;
    if !signed_in.success() {
        return Err(Refusal::Other(format!(
            "The board didn't accept that username and password ({user}). Check the name before the @ in the address is the username you chose when you prepared the board, and use its password (the guide shows the default)."
        )));
    }
    let mut channel = session
        .channel_open_session()
        .await
        .map_err(|_| unreachable())?;
    channel
        .exec(true, command)
        .await
        .map_err(|_| unreachable())?;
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
        _ => Err(Refusal::Other(
            "The board couldn't save the key. Check there is free space on it, then try again."
                .to_owned(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use russh::{
        keys::{Algorithm, HashAlg, PrivateKey},
        server,
    };

    use super::{
        BoardAccess, Record, Refusal, Seen, admit, classify, install, judge_known_host, observe,
        public_key,
    };

    #[test]
    fn ssh_complaints_become_plain_states() {
        assert_eq!(
            classify(
                "debian@beaglebone.local: Permission denied (publickey,password).",
                "ssh-ed25519 AAAA k".into()
            ),
            Some(BoardAccess::NeedsKey {
                public_key: "ssh-ed25519 AAAA k".into()
            })
        );
        // What `ssh` prints for a changed identity ends with the same last line
        // as for a board it has never met; only the first is a changed one.
        assert!(matches!(
            classify(
                "WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!\nHost key verification failed.",
                String::new()
            ),
            Some(BoardAccess::Failed(message)) if message.contains("identity has changed")
        ));
        assert!(matches!(
            classify("ssh: Could not resolve hostname raspberrypi.local", String::new()),
            Some(BoardAccess::Failed(message)) if message.contains("Couldn't find your board")
        ));
    }

    #[test]
    fn a_board_never_met_is_asked_about_not_recorded() {
        // `StrictHostKeyChecking=yes` on first contact.
        let never_met = "No ED25519 host key is known for raspberrypi.local and you have requested strict checking.\nHost key verification failed.";
        assert_eq!(classify(never_met, String::new()), None);
        // The password path refuses it too, with nothing for the person to
        // misread as a changed identity.
        assert_eq!(judge_known_host(&Ok(false)), Ok(false));
        assert_ne!(Refusal::Unknown.text(), Refusal::Changed.text());
    }

    /// A stand-in board: counts password attempts and accepts none.
    struct Board {
        attempts: Arc<AtomicUsize>,
    }

    impl server::Handler for Board {
        type Error = russh::Error;
        fn auth_password(
            &mut self,
            _: &str,
            _: &str,
        ) -> impl Future<Output = Result<server::Auth, Self::Error>> + Send {
            self.attempts.fetch_add(1, Ordering::SeqCst);
            std::future::ready(Ok(server::Auth::reject()))
        }
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "the test owns the stand-in board's tasks and stops them"
    )]
    async fn board() -> (u16, String, Arc<AtomicUsize>, tokio::task::JoinHandle<()>) {
        let key = PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519)
            .expect("host key");
        let fingerprint = key.public_key().fingerprint(HashAlg::Sha256).to_string();
        let config = Arc::new(server::Config {
            keys: vec![key],
            auth_rejection_time: Duration::ZERO,
            auth_rejection_time_initial: Some(Duration::ZERO),
            ..Default::default()
        });
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("listener");
        let port = listener.local_addr().expect("address").port();
        let attempts = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&attempts);
        let task = tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                let handler = Board {
                    attempts: Arc::clone(&counter),
                };
                let config = Arc::clone(&config);
                tokio::spawn(async move {
                    if let Ok(session) = server::run_stream(config, socket, handler).await {
                        let _ = session.await;
                    }
                });
            }
        });
        (port, fingerprint, attempts, task)
    }

    #[tokio::test]
    async fn an_unknown_board_gets_no_password_until_the_person_confirms_it() {
        let home = tempfile::tempdir().expect("home");
        let (port, fingerprint, attempts, server) = board().await;
        let record = Record {
            path: Some(home.path().join("known_hosts")),
            port,
        };
        let recorded = || std::fs::read_to_string(home.path().join("known_hosts")).ok();

        // First contact: the identity is shown, nothing is recorded.
        match observe("127.0.0.1", &record).await {
            Ok(Seen::Unknown {
                fingerprint: seen, ..
            }) => assert_eq!(seen, fingerprint),
            _ => panic!("expected a board never met"),
        }
        assert_eq!(recorded(), None);

        // The password path refuses it before signing in.
        let refused = install("pi", "127.0.0.1", "secret", "true", &record).await;
        assert_eq!(refused, Err(Refusal::Unknown));
        assert_eq!(attempts.load(Ordering::SeqCst), 0, "the password was sent");
        assert_eq!(recorded(), None);

        // Confirming some other identity records nothing and asks again.
        assert_eq!(
            admit("127.0.0.1", "SHA256:somebody-else", &record).await,
            Err(BoardAccess::ConfirmIdentity {
                fingerprint: fingerprint.clone()
            })
        );
        assert_eq!(recorded(), None);

        // Confirming this one records it; only now does the password go out.
        assert_eq!(admit("127.0.0.1", &fingerprint, &record).await, Ok(()));
        assert!(recorded().is_some());
        assert!(matches!(
            observe("127.0.0.1", &record).await,
            Ok(Seen::Known)
        ));
        let signed_in = install("pi", "127.0.0.1", "secret", "true", &record).await;
        assert!(matches!(signed_in, Err(Refusal::Other(_))), "{signed_in:?}");
        assert_eq!(attempts.load(Ordering::SeqCst), 1);
        server.abort();
    }

    #[test]
    fn a_changed_identity_is_told_apart_from_an_unreadable_record() {
        assert_eq!(judge_known_host(&Ok(true)), Ok(true));
        assert_eq!(judge_known_host(&Ok(false)), Ok(false));
        assert_eq!(
            judge_known_host(&Err(russh::keys::Error::KeyChanged { line: 3 })),
            Err(Refusal::Changed)
        );
        let unreadable = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        assert_eq!(
            judge_known_host(&Err(russh::keys::Error::from(unreadable))),
            Err(Refusal::Unreadable)
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_key_without_its_public_half_does_not_wait_for_an_answer() {
        let home = tempfile::tempdir().expect("home");
        std::fs::create_dir_all(home.path().join(".ssh")).expect("ssh dir");
        // `ssh-keygen` asks "Overwrite (y/n)?" here; nobody can answer.
        std::fs::write(home.path().join(".ssh/id_ed25519"), "not a key\n").expect("key");
        let started = std::time::Instant::now();
        let made = public_key(home.path()).await;
        if made == Err(super::NO_SSH.to_owned()) {
            return;
        }
        assert!(made.is_err(), "{made:?}");
        assert!(
            started.elapsed() < super::STEP / 2,
            "{:?}",
            started.elapsed()
        );
        assert_eq!(
            std::fs::read_to_string(home.path().join(".ssh/id_ed25519")).expect("key"),
            "not a key\n",
            "the existing key is never overwritten"
        );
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
