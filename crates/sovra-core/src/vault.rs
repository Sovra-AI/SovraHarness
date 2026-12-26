//! Pure local-data encryption domain: envelope header recognition, cipher port,
//! recovery-key formatting, brute-force backoff, and UI/runtime protocol.
//!
//! No IO, no clocks, no randomness and no cryptographic crates live here:
//! `sovra-providers` implements [`VaultCipher`] (AES-256-GCM + Argon2id +
//! `zeroize`), and `sovra-runtime` owns lifecycle, migration, timers and files.

use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};

/// Magic prefix of every Sovra local-encryption envelope (`SVE1`).
pub const SVE1_MAGIC: &[u8; 4] = b"SVE1";

/// Minimum passphrase length for local data encryption (matches account passwords).
pub const MIN_VAULT_PASSPHRASE_CHARS: usize = crate::auth::MIN_PASSWORD_CHARS;

/// Raw byte length of a recovery key (160 bits = 32 Crockford Base32 characters).
pub const RECOVERY_KEY_BYTES: usize = 20;

/// Unambiguous Crockford Base32 alphabet (omits `I`, `L`, `O`, `U`).
const CROCKFORD_ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// Returns `true` when `bytes` begins with the `SVE1` encrypted envelope header.
#[must_use]
pub fn is_encrypted_blob(bytes: &[u8]) -> bool {
    bytes.len() >= SVE1_MAGIC.len() && &bytes[..SVE1_MAGIC.len()] == SVE1_MAGIC
}

/// Errors returned by local-encryption operations. Messages never include
/// passphrases, recovery keys or raw key bytes.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum VaultError {
    #[error("Sovra is locked. Unlock it to access your encrypted data.")]
    Locked,
    #[error("That passphrase isn't right. Check for typos and try again.")]
    WrongPassphrase,
    #[error("That recovery key isn't right. Check every group of four characters and try again.")]
    WrongRecoveryKey,
    #[error(
        "Encrypted local data could not be verified. It may be damaged or encrypted with a different setup."
    )]
    InvalidCiphertext,
    #[error("Local encryption failed: {0}")]
    Crypto(String),
    #[error("Local encryption storage failed: {0}")]
    Storage(String),
    #[error("{0}")]
    Unavailable(String),
}

/// Port implemented by `sovra-providers` using AES-256-GCM and a zeroized 256-bit DEK.
pub trait VaultCipher: Send + Sync {
    /// Encrypts `plaintext` into a self-describing `SVE1` envelope bound to `domain` and `aad`.
    fn encrypt(&self, domain: &str, aad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, VaultError>;

    /// Verifies and decrypts an `SVE1` envelope bound to `domain` and `aad`.
    fn decrypt(&self, domain: &str, aad: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, VaultError>;
}

enum VaultAccess {
    Plaintext,
    Locked,
    Unlocked(Arc<dyn VaultCipher>),
}

/// Thread-safe handle shared by all local storage adapters.
///
/// - `Plaintext`: local encryption is off; reads/writes pass through unchanged.
/// - `Locked`: local encryption is on, but the DEK is not in memory; every read/write
///   fails closed with [`VaultError::Locked`].
/// - `Unlocked`: local encryption is on and active; writes produce `SVE1` envelopes and
///   reads verify and decrypt them.
#[derive(Clone)]
pub struct SharedVaultCipher {
    inner: Arc<RwLock<VaultAccess>>,
}

impl std::fmt::Debug for SharedVaultCipher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = match self.inner.read() {
            Ok(guard) => match &*guard {
                VaultAccess::Plaintext => "Plaintext",
                VaultAccess::Locked => "Locked",
                VaultAccess::Unlocked(_) => "Unlocked",
            },
            Err(_) => "Poisoned",
        };
        f.debug_struct("SharedVaultCipher")
            .field("state", &state)
            .finish()
    }
}

impl Default for SharedVaultCipher {
    fn default() -> Self {
        Self::plaintext()
    }
}

impl SharedVaultCipher {
    #[must_use]
    pub fn plaintext() -> Self {
        Self {
            inner: Arc::new(RwLock::new(VaultAccess::Plaintext)),
        }
    }

    #[must_use]
    pub fn locked() -> Self {
        Self {
            inner: Arc::new(RwLock::new(VaultAccess::Locked)),
        }
    }

    #[must_use]
    pub fn unlocked(cipher: Arc<dyn VaultCipher>) -> Self {
        Self {
            inner: Arc::new(RwLock::new(VaultAccess::Unlocked(cipher))),
        }
    }

    #[must_use]
    pub fn is_encrypted(&self) -> bool {
        self.inner
            .read()
            .is_ok_and(|guard| !matches!(&*guard, VaultAccess::Plaintext))
    }

    #[must_use]
    pub fn is_locked(&self) -> bool {
        self.inner
            .read()
            .is_ok_and(|guard| matches!(&*guard, VaultAccess::Locked))
    }

    #[must_use]
    pub fn is_unlocked(&self) -> bool {
        self.inner
            .read()
            .is_ok_and(|guard| matches!(&*guard, VaultAccess::Unlocked(_)))
    }

    pub fn set_plaintext(&self) {
        if let Ok(mut guard) = self.inner.write() {
            *guard = VaultAccess::Plaintext;
        }
    }

    /// Drops the active cipher (triggering zeroization of the DEK) and enters `Locked`.
    pub fn lock(&self) {
        if let Ok(mut guard) = self.inner.write() {
            *guard = VaultAccess::Locked;
        }
    }

    pub fn unlock(&self, cipher: Arc<dyn VaultCipher>) {
        if let Ok(mut guard) = self.inner.write() {
            *guard = VaultAccess::Unlocked(cipher);
        }
    }

    /// Returns the active cipher when unlocked, `Ok(None)` when plaintext, or `Err(Locked)`.
    pub fn cipher(&self) -> Result<Option<Arc<dyn VaultCipher>>, VaultError> {
        let guard = self
            .inner
            .read()
            .map_err(|_| VaultError::Unavailable("Vault lock was poisoned.".into()))?;
        match &*guard {
            VaultAccess::Plaintext => Ok(None),
            VaultAccess::Locked => Err(VaultError::Locked),
            VaultAccess::Unlocked(cipher) => Ok(Some(Arc::clone(cipher))),
        }
    }

    /// Encrypts `plaintext` when unlocked, passes through when plaintext, or fails closed when locked.
    pub fn encrypt_for(
        &self,
        domain: &str,
        aad: &[u8],
        plaintext: &[u8],
    ) -> Result<Vec<u8>, VaultError> {
        match self.cipher()? {
            None => Ok(plaintext.to_vec()),
            Some(cipher) => cipher.encrypt(domain, aad, plaintext),
        }
    }

    /// Decrypts `stored` when it carries the `SVE1` envelope.
    ///
    /// Fails closed if the vault is locked, or if encrypted bytes are encountered while
    /// the vault is not unlocked. Legacy unencrypted bytes pass through when unlocked
    /// (allowing smooth reads of files created before migration) unless `require_encrypted`
    /// is set.
    pub fn decrypt_for(
        &self,
        domain: &str,
        aad: &[u8],
        stored: &[u8],
    ) -> Result<Vec<u8>, VaultError> {
        let cipher = self.cipher()?;
        if is_encrypted_blob(stored) {
            let Some(cipher) = cipher else {
                return Err(VaultError::Locked);
            };
            cipher.decrypt(domain, aad, stored)
        } else {
            Ok(stored.to_vec())
        }
    }

    /// Like [`Self::decrypt_for`], but refuses plaintext bytes whenever encryption is active.
    pub fn decrypt_strict(
        &self,
        domain: &str,
        aad: &[u8],
        stored: &[u8],
    ) -> Result<Vec<u8>, VaultError> {
        let cipher = self.cipher()?;
        match cipher {
            None => {
                if is_encrypted_blob(stored) {
                    Err(VaultError::Locked)
                } else {
                    Ok(stored.to_vec())
                }
            }
            Some(cipher) => {
                if !is_encrypted_blob(stored) {
                    return Err(VaultError::InvalidCiphertext);
                }
                cipher.decrypt(domain, aad, stored)
            }
        }
    }
}

/// How Sovra unlocks local encryption on startup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnlockMode {
    /// Ask for the local encryption passphrase every time Sovra opens.
    #[default]
    PassphraseEveryLaunch,
    /// Wrap the encryption key with a secret stored in the OS keychain so Sovra
    /// unlocks automatically while the person is signed in to their desktop account.
    OsKeychainAutoUnlock,
}

impl UnlockMode {
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::PassphraseEveryLaunch => "Ask for my passphrase when Sovra opens",
            Self::OsKeychainAutoUnlock => "Unlock automatically while signed in to this computer",
        }
    }
}

/// Optional idle auto-lock period while local encryption is enabled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoLockDuration {
    #[default]
    Off,
    Minutes15,
    Minutes30,
    Minutes60,
}

impl AutoLockDuration {
    pub const ALL: [Self; 4] = [Self::Off, Self::Minutes15, Self::Minutes30, Self::Minutes60];

    #[must_use]
    pub const fn minutes(self) -> Option<u32> {
        match self {
            Self::Off => None,
            Self::Minutes15 => Some(15),
            Self::Minutes30 => Some(30),
            Self::Minutes60 => Some(60),
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Minutes15 => "15 minutes",
            Self::Minutes30 => "30 minutes",
            Self::Minutes60 => "1 hour",
        }
    }
}

/// Current local-encryption status shown on the Unlock screen and in Settings.
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent UI state flags for vault status snapshot"
)]
#[derive(Clone, PartialEq, Eq, Default)]
pub struct VaultStatus {
    /// True once the runtime has checked `vault.json` at startup.
    pub loaded: bool,
    /// True when local encryption is enabled for this profile.
    pub enabled: bool,
    /// True when local encryption is enabled and the DEK is not in memory.
    pub locked: bool,
    pub unlock_mode: UnlockMode,
    pub auto_lock: AutoLockDuration,
    pub has_recovery_key: bool,
    /// False in `SOVRA_DEV=1` debug launches (dev plaintext store is never used for vault keys).
    pub keychain_available: bool,
    pub busy: bool,
    pub error: Option<String>,
    pub notice: Option<String>,
    /// One-time recovery key shown right after enabling encryption or regenerating it.
    /// Never written to disk; cleared once the user confirms they saved it.
    pub pending_recovery_key: Option<String>,
    /// Human-readable names of local stores protected by this vault.
    pub encrypted_stores: Vec<String>,
    /// Plain-English honesty list of files outside Sovra's encryption boundary.
    pub outside_boundary: Vec<String>,
}

impl std::fmt::Debug for VaultStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VaultStatus")
            .field("loaded", &self.loaded)
            .field("enabled", &self.enabled)
            .field("locked", &self.locked)
            .field("unlock_mode", &self.unlock_mode)
            .field("auto_lock", &self.auto_lock)
            .field("has_recovery_key", &self.has_recovery_key)
            .field("keychain_available", &self.keychain_available)
            .field("busy", &self.busy)
            .field("error", &self.error)
            .field("notice", &self.notice)
            .field(
                "pending_recovery_key",
                &self.pending_recovery_key.as_ref().map(|_| "…"),
            )
            .field("encrypted_stores", &self.encrypted_stores)
            .field("outside_boundary", &self.outside_boundary)
            .finish()
    }
}

/// Default plain-English list of stores protected when local encryption is enabled.
#[must_use]
pub fn default_encrypted_store_labels() -> Vec<String> {
    vec![
        "Your chats, saved memories, documents, and projects".into(),
        "Chat attachments and coding file undo snapshots".into(),
        "Your coding sessions and saved transcripts".into(),
        "Schedules, notifications, AI settings, and linked service lists".into(),
        "Your Groups history, plugin data, terminal rules, and paired phones".into(),
    ]
}

/// Default plain-English disclosure of what stays outside Sovra's encryption boundary.
#[must_use]
pub fn default_outside_boundary_labels() -> Vec<String> {
    vec![
        "Public AI downloads (such as Laya and local voice files — no personal data)".into(),
        "Data kept by other apps on this computer (Chrome, WhatsApp, or local databases)".into(),
        "App activity logs (owner-only folder) and folders you opened outside Sovra".into(),
        "Messages you send to online AI services, linked apps, or Groups".into(),
    ]
}

/// Commands from the UI to manage local encryption and lock/unlock state.
#[derive(Clone, PartialEq, Eq)]
pub enum VaultCommand {
    /// Read current vault status.
    Load,
    /// Enable local encryption (during setup or from Settings), migrating existing stores.
    Enable {
        passphrase: String,
        unlock_mode: UnlockMode,
        auto_lock: AutoLockDuration,
    },
    /// Clear the one-time recovery key from memory after the user confirms saving it.
    AcknowledgeRecoveryKey,
    /// Unlock a locked vault using the passphrase.
    UnlockWithPassphrase { passphrase: String },
    /// Unlock a locked vault using the recovery key and set a new passphrase.
    UnlockWithRecoveryKey {
        recovery_key: String,
        new_passphrase: String,
    },
    /// Flush encrypted stores, wipe the DEK from memory, and show the Unlock screen.
    Lock,
    /// Re-wrap the DEK with a new passphrase (instant; no bulk re-encryption).
    ChangePassphrase {
        current_passphrase: String,
        new_passphrase: String,
    },
    /// Switch between passphrase-every-launch and OS-keychain auto-unlock.
    SetUnlockMode {
        current_passphrase: String,
        unlock_mode: UnlockMode,
    },
    /// Update the idle auto-lock period.
    SetAutoLock { auto_lock: AutoLockDuration },
    /// Generate a fresh recovery key, replacing any previous recovery slot.
    RegenerateRecoveryKey { current_passphrase: String },
    /// Decrypt covered stores back to plaintext and remove the local vault.
    Disable { current_passphrase: String },
}

impl std::fmt::Debug for VaultCommand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Load => f.write_str("Load"),
            Self::Enable {
                unlock_mode,
                auto_lock,
                ..
            } => f
                .debug_struct("Enable")
                .field("unlock_mode", unlock_mode)
                .field("auto_lock", auto_lock)
                .finish_non_exhaustive(),
            Self::AcknowledgeRecoveryKey => f.write_str("AcknowledgeRecoveryKey"),
            Self::UnlockWithPassphrase { .. } => f.write_str("UnlockWithPassphrase { … }"),
            Self::UnlockWithRecoveryKey { .. } => f.write_str("UnlockWithRecoveryKey { … }"),
            Self::Lock => f.write_str("Lock"),
            Self::ChangePassphrase { .. } => f.write_str("ChangePassphrase { … }"),
            Self::SetUnlockMode { unlock_mode, .. } => f
                .debug_struct("SetUnlockMode")
                .field("unlock_mode", unlock_mode)
                .finish_non_exhaustive(),
            Self::SetAutoLock { auto_lock } => f
                .debug_struct("SetAutoLock")
                .field("auto_lock", auto_lock)
                .finish(),
            Self::RegenerateRecoveryKey { .. } => f.write_str("RegenerateRecoveryKey { … }"),
            Self::Disable { .. } => f.write_str("Disable { … }"),
        }
    }
}

/// Notifications from `VaultRuntime` to the UI.
#[derive(Clone, PartialEq, Eq)]
pub enum VaultEvent {
    Status(VaultStatus),
    Unlocked,
    Locked,
    RecoveryKeyReady { recovery_key: String },
    Failed { message: String },
}

impl std::fmt::Debug for VaultEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Status(status) => f.debug_tuple("Status").field(status).finish(),
            Self::Unlocked => f.write_str("Unlocked"),
            Self::Locked => f.write_str("Locked"),
            Self::RecoveryKeyReady { .. } => f.write_str("RecoveryKeyReady { … }"),
            Self::Failed { message } => f.debug_struct("Failed").field("message", message).finish(),
        }
    }
}

impl VaultStatus {
    pub fn apply(&mut self, event: &VaultEvent) {
        match event {
            VaultEvent::Status(status) => *self = status.clone(),
            VaultEvent::Unlocked => {
                self.locked = false;
                self.busy = false;
                self.error = None;
            }
            VaultEvent::Locked => {
                self.locked = true;
                self.busy = false;
                self.error = None;
                self.pending_recovery_key = None;
            }
            VaultEvent::RecoveryKeyReady { recovery_key } => {
                self.pending_recovery_key = Some(recovery_key.clone());
                self.has_recovery_key = true;
                self.busy = false;
                self.error = None;
            }
            VaultEvent::Failed { message } => {
                self.busy = false;
                self.error = Some(message.clone());
            }
        }
    }
}

/// Formats 20 random bytes (160 bits) into 8 hyphen-separated 4-character Crockford Base32 groups:
/// `XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX`.
#[must_use]
pub fn format_recovery_key(raw: &[u8; RECOVERY_KEY_BYTES]) -> String {
    let mut chars = Vec::with_capacity(32);
    let mut bit_buffer: u32 = 0;
    let mut bit_count: u8 = 0;
    for &byte in raw {
        bit_buffer = (bit_buffer << 8) | u32::from(byte);
        bit_count += 8;
        while bit_count >= 5 {
            bit_count -= 5;
            let idx = ((bit_buffer >> bit_count) & 0x1f) as usize;
            chars.push(char::from(CROCKFORD_ALPHABET[idx]));
        }
    }
    let mut formatted = String::with_capacity(39);
    for (i, ch) in chars.into_iter().enumerate() {
        if i > 0 && i % 4 == 0 {
            formatted.push('-');
        }
        formatted.push(ch);
    }
    formatted
}

/// Parses a Crockford Base32 recovery key back into its 20 raw bytes.
///
/// Tolerates whitespace, hyphens, lowercase letters, and common lookalike typos
/// (`I`/`L` -> `1`, `O` -> `0`).
pub fn parse_recovery_key(input: &str) -> Result<[u8; RECOVERY_KEY_BYTES], VaultError> {
    let mut values = Vec::with_capacity(32);
    for ch in input.chars() {
        if ch == '-' || ch.is_whitespace() {
            continue;
        }
        let normalized = match ch.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            other => other,
        };
        let byte = u8::try_from(normalized).map_err(|_| VaultError::WrongRecoveryKey)?;
        let idx = CROCKFORD_ALPHABET
            .iter()
            .position(|&candidate| candidate == byte)
            .ok_or(VaultError::WrongRecoveryKey)?;
        values.push(u8::try_from(idx).map_err(|_| VaultError::WrongRecoveryKey)?);
    }
    if values.len() != 32 {
        return Err(VaultError::WrongRecoveryKey);
    }
    let mut out = [0_u8; RECOVERY_KEY_BYTES];
    let mut bit_buffer: u32 = 0;
    let mut bit_count: u8 = 0;
    let mut out_idx = 0;
    for value in values {
        bit_buffer = (bit_buffer << 5) | u32::from(value);
        bit_count += 5;
        while bit_count >= 8 {
            bit_count -= 8;
            out[out_idx] = ((bit_buffer >> bit_count) & 0xff) as u8;
            out_idx += 1;
        }
    }
    if out_idx != RECOVERY_KEY_BYTES {
        return Err(VaultError::WrongRecoveryKey);
    }
    Ok(out)
}

/// Pure exponential backoff state machine for local password sign-in and vault unlock.
///
/// Allows 3 consecutive attempts with no delay so normal typos are frictionless, then
/// adds bounded backoff (`1s -> 2s -> 4s -> 8s -> 15s`) until a valid attempt succeeds.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AuthThrottle {
    consecutive_failures: u32,
    blocked_until_ms: i64,
}

impl AuthThrottle {
    const FREE_ATTEMPTS: u32 = 3;
    const BASE_DELAY_MS: i64 = 1_000;
    const MAX_DELAY_MS: i64 = 15_000;

    /// Returns remaining wait time in milliseconds if the caller must wait before retrying.
    #[must_use]
    pub fn retry_after_ms(&self, now_ms: i64) -> Option<u64> {
        if now_ms < self.blocked_until_ms {
            u64::try_from(self.blocked_until_ms.saturating_sub(now_ms)).ok()
        } else {
            None
        }
    }

    pub fn record_failure(&mut self, now_ms: i64) {
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        if self.consecutive_failures >= Self::FREE_ATTEMPTS {
            let shift = (self.consecutive_failures - Self::FREE_ATTEMPTS).min(4);
            let delay = (Self::BASE_DELAY_MS << shift).min(Self::MAX_DELAY_MS);
            self.blocked_until_ms = now_ms.saturating_add(delay);
        }
    }

    pub fn record_success(&mut self) {
        self.consecutive_failures = 0;
        self.blocked_until_ms = 0;
    }

    #[must_use]
    pub fn failures(&self) -> u32 {
        self.consecutive_failures
    }

    #[must_use]
    pub fn wait_message(remaining_ms: u64) -> String {
        let secs = remaining_ms.div_ceil(1_000).max(1);
        if secs == 1 {
            "Too many attempts. Wait 1 second and try again.".into()
        } else {
            format!("Too many attempts. Wait {secs} seconds and try again.")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct XorTestCipher(u8);

    impl VaultCipher for XorTestCipher {
        fn encrypt(
            &self,
            _domain: &str,
            _aad: &[u8],
            plaintext: &[u8],
        ) -> Result<Vec<u8>, VaultError> {
            let mut out = SVE1_MAGIC.to_vec();
            out.extend(plaintext.iter().map(|b| b ^ self.0));
            Ok(out)
        }

        fn decrypt(
            &self,
            _domain: &str,
            _aad: &[u8],
            ciphertext: &[u8],
        ) -> Result<Vec<u8>, VaultError> {
            let body = ciphertext
                .strip_prefix(SVE1_MAGIC)
                .ok_or(VaultError::InvalidCiphertext)?;
            Ok(body.iter().map(|b| b ^ self.0).collect())
        }
    }

    #[test]
    fn recovery_key_round_trips_and_tolerates_typos() {
        let raw = [
            0x01, 0x23, 0x45, 0x67, 0x89, 0xAB, 0xCD, 0xEF, 0x10, 0x32, 0x54, 0x76, 0x98, 0xBA,
            0xDC, 0xFE, 0x00, 0xFF, 0xAA, 0x55,
        ];
        let formatted = format_recovery_key(&raw);
        assert_eq!(formatted.len(), 39);
        assert_eq!(formatted.matches('-').count(), 7);
        assert_eq!(parse_recovery_key(&formatted), Ok(raw));

        // Lowercase, spaces, and lookalike letters O/I/L map cleanly.
        let messy = formatted
            .to_ascii_lowercase()
            .replace('-', " ")
            .replace('0', "o")
            .replace('1', "l");
        assert_eq!(parse_recovery_key(&messy), Ok(raw));

        assert_eq!(
            parse_recovery_key("short"),
            Err(VaultError::WrongRecoveryKey)
        );
        assert_eq!(
            parse_recovery_key("UUUU-UUUU-UUUU-UUUU-UUUU-UUUU-UUUU-UUUU"),
            Err(VaultError::WrongRecoveryKey)
        );
    }

    #[test]
    fn shared_vault_cipher_fails_closed_when_locked() {
        let shared = SharedVaultCipher::locked();
        assert!(shared.is_encrypted());
        assert!(shared.is_locked());
        assert_eq!(
            shared.encrypt_for("test", b"a", b"secret"),
            Err(VaultError::Locked)
        );
        assert_eq!(
            shared.decrypt_for("test", b"a", b"plain"),
            Err(VaultError::Locked)
        );

        shared.unlock(Arc::new(XorTestCipher(0x5A)));
        assert!(shared.is_unlocked());
        let enc = shared
            .encrypt_for("test", b"a", b"secret")
            .expect("encrypts when unlocked");
        assert!(is_encrypted_blob(&enc));
        assert_ne!(enc, b"secret");
        assert_eq!(
            shared.decrypt_for("test", b"a", &enc).expect("decrypts"),
            b"secret"
        );

        shared.lock();
        assert_eq!(
            shared.decrypt_for("test", b"a", &enc),
            Err(VaultError::Locked)
        );

        shared.set_plaintext();
        assert!(!shared.is_encrypted());
        // Encrypted blob still refuses to pass through as plaintext when vault is off!
        assert_eq!(
            shared.decrypt_for("test", b"a", &enc),
            Err(VaultError::Locked)
        );
        assert_eq!(
            shared
                .decrypt_for("test", b"a", b"plain")
                .expect("plaintext ok"),
            b"plain"
        );
    }

    #[test]
    fn throttle_backs_off_after_three_failures_and_resets_on_success() {
        let mut throttle = AuthThrottle::default();
        assert_eq!(throttle.retry_after_ms(10_000), None);
        throttle.record_failure(10_000);
        assert_eq!(throttle.retry_after_ms(10_000), None);
        throttle.record_failure(10_100);
        assert_eq!(throttle.retry_after_ms(10_100), None);
        throttle.record_failure(10_200);
        assert_eq!(throttle.retry_after_ms(10_200), Some(1_000));
        assert_eq!(throttle.retry_after_ms(11_200), None);
        throttle.record_failure(11_200);
        assert_eq!(throttle.retry_after_ms(11_200), Some(2_000));
        throttle.record_failure(13_200);
        assert_eq!(throttle.retry_after_ms(13_200), Some(4_000));
        throttle.record_failure(17_200);
        assert_eq!(throttle.retry_after_ms(17_200), Some(8_000));
        throttle.record_failure(25_200);
        assert_eq!(throttle.retry_after_ms(25_200), Some(15_000));
        throttle.record_failure(40_200);
        assert_eq!(throttle.retry_after_ms(40_200), Some(15_000));
        throttle.record_success();
        assert_eq!(throttle.retry_after_ms(40_200), None);
        assert_eq!(throttle.failures(), 0);
    }

    #[test]
    fn vault_commands_and_events_never_debug_secrets() {
        let secret = "super-secret-passphrase-123";
        let key = "ABCD-EFGH-JKLM-NPQR-STUV-WXYZ-2345-6789";
        for cmd in [
            VaultCommand::Enable {
                passphrase: secret.into(),
                unlock_mode: UnlockMode::PassphraseEveryLaunch,
                auto_lock: AutoLockDuration::Off,
            },
            VaultCommand::UnlockWithPassphrase {
                passphrase: secret.into(),
            },
            VaultCommand::UnlockWithRecoveryKey {
                recovery_key: key.into(),
                new_passphrase: secret.into(),
            },
            VaultCommand::ChangePassphrase {
                current_passphrase: secret.into(),
                new_passphrase: secret.into(),
            },
            VaultCommand::Disable {
                current_passphrase: secret.into(),
            },
        ] {
            let dbg = format!("{cmd:?}");
            assert!(!dbg.contains(secret));
            assert!(!dbg.contains(key));
        }
        let evt = VaultEvent::RecoveryKeyReady {
            recovery_key: key.into(),
        };
        assert!(!format!("{evt:?}").contains(key));
        let status = VaultStatus {
            pending_recovery_key: Some(key.into()),
            ..VaultStatus::default()
        };
        assert!(!format!("{status:?}").contains(key));
    }
}
