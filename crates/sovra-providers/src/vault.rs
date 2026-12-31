//! Local-data encryption engine: `SVE1` AES-256-GCM envelope cipher, Argon2id
//! passphrase wrapping, recovery-key wrapping, optional OS-keychain auto-unlock,
//! and atomic `vault.json` manifest management.
//!
//! Sync by design: `sovra-runtime` runs vault operations via `spawn_blocking`.
//! No `unsafe`, no secret values in `Debug` output, and all key material is
//! held in `Zeroizing` wrappers so it is wiped when dropped.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use aes_gcm::aead::{Aead as _, KeyInit as _, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::{Deserialize, Serialize};
use sovra_core::models::ModelSecret;
use sovra_core::vault::{
    AutoLockDuration, MIN_VAULT_PASSPHRASE_CHARS, RECOVERY_KEY_BYTES, SVE1_MAGIC, UnlockMode,
    VaultCipher, VaultError, VaultStatus, default_encrypted_store_labels,
    default_outside_boundary_labels, format_recovery_key, parse_recovery_key,
};
use zeroize::{Zeroize as _, Zeroizing};

use crate::CredentialStore;

/// Current on-disk manifest format version.
pub const VAULT_MANIFEST_VERSION: u32 = 1;

/// Production Argon2id memory cost in KiB (64 MiB).
pub const DEFAULT_ARGON2_M_KIB: u32 = 65_536;
/// Production Argon2id time cost (iterations).
pub const DEFAULT_ARGON2_T_COST: u32 = 3;
/// Production Argon2id parallelism (lanes).
pub const DEFAULT_ARGON2_P_COST: u32 = 1;

/// OWASP-aligned minimum Argon2id memory cost in KiB (19 MiB).
pub const MIN_ARGON2_M_KIB: u32 = 19_456;
/// OWASP-aligned minimum Argon2id time cost.
pub const MIN_ARGON2_T_COST: u32 = 2;
/// OWASP-aligned minimum Argon2id parallelism.
pub const MIN_ARGON2_P_COST: u32 = 1;

/// Upper bounds when loading a manifest from disk so a tampered manifest cannot
/// cause unbounded memory or CPU exhaustion.
const MAX_ARGON2_M_KIB: u32 = 1_048_576;
const MAX_ARGON2_T_COST: u32 = 64;
const MAX_ARGON2_P_COST: u32 = 16;

const FLAG_SINGLE_SHOT: u8 = 0x01;
const FLAG_CHUNKED: u8 = 0x02;
const CHUNK_SIZE: usize = 64 * 1024;
const NONCE_BYTES: usize = 12;
const CHUNK_NONCE_PREFIX_BYTES: usize = 8;
const TAG_BYTES: usize = 16;
const KEY_BYTES: usize = 32;
const SALT_BYTES: usize = 16;

const MANIFEST_FILENAME: &str = "vault.json";
const KEY_CHECK_DOMAIN: &str = "vault/key-check";
const KEY_CHECK_PLAINTEXT: &[u8] = b"sovra-vault-ok-v1";
const KEY_CHECK_AAD: &[u8] = b"sovra-vault:v1:key-check";
const PASSPHRASE_WRAP_AAD: &[u8] = b"sovra-vault:v1:dek:passphrase";
const RECOVERY_WRAP_AAD: &[u8] = b"sovra-vault:v1:dek:recovery";
const KEYCHAIN_WRAP_AAD: &[u8] = b"sovra-vault:v1:dek:keychain";
const RECOVERY_KEK_CONTEXT: &str = "sovra-local-v1:recovery-kek";

/// AES-256-GCM implementation of [`VaultCipher`] producing `SVE1` envelopes.
///
/// Each encryption derives a per-domain 256-bit subkey via BLAKE3 KDF from the
/// zeroized master DEK. Payloads `<= 64 KiB` use single-shot AEAD (`0x01`);
/// larger payloads use 64 KiB chunked AEAD (`0x02`) with chunk-index and
/// finality binding.
pub struct AesGcmVaultCipher {
    dek: Zeroizing<[u8; KEY_BYTES]>,
}

impl std::fmt::Debug for AesGcmVaultCipher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AesGcmVaultCipher { .. }")
    }
}

impl AesGcmVaultCipher {
    /// Creates a cipher owning a zeroized 256-bit DEK.
    #[must_use]
    pub fn new(dek: [u8; KEY_BYTES]) -> Self {
        Self {
            dek: Zeroizing::new(dek),
        }
    }

    fn from_zeroizing(dek: Zeroizing<[u8; KEY_BYTES]>) -> Self {
        Self { dek }
    }

    fn derive_subkey(&self, domain: &str) -> Zeroizing<[u8; KEY_BYTES]> {
        derive_domain_subkey(&self.dek, domain)
    }
}

impl VaultCipher for AesGcmVaultCipher {
    fn encrypt(&self, domain: &str, aad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, VaultError> {
        let subkey = self.derive_subkey(domain);
        let cipher = Aes256Gcm::new_from_slice(&*subkey)
            .map_err(|_| VaultError::Crypto("Failed to initialize AES-256-GCM cipher.".into()))?;

        if plaintext.len() <= CHUNK_SIZE {
            let nonce = random_bytes::<NONCE_BYTES>()?;
            let full_aad = build_aad_prefix(FLAG_SINGLE_SHOT, domain, aad)?;
            let ct = cipher
                .encrypt(
                    Nonce::from_slice(&nonce),
                    Payload {
                        msg: plaintext,
                        aad: &full_aad,
                    },
                )
                .map_err(|_| VaultError::Crypto("Failed to encrypt local data.".into()))?;
            let mut out = Vec::with_capacity(SVE1_MAGIC.len() + 1 + NONCE_BYTES + ct.len());
            out.extend_from_slice(SVE1_MAGIC);
            out.push(FLAG_SINGLE_SHOT);
            out.extend_from_slice(&nonce);
            out.extend_from_slice(&ct);
            return Ok(out);
        }

        let prefix = random_bytes::<CHUNK_NONCE_PREFIX_BYTES>()?;
        let mut full_aad = build_aad_prefix(FLAG_CHUNKED, domain, aad)?;
        let aad_base_len = full_aad.len();

        let total_chunks = plaintext.chunks(CHUNK_SIZE).len();
        let estimated_len = SVE1_MAGIC.len()
            + 1
            + CHUNK_NONCE_PREFIX_BYTES
            + plaintext.len()
            + total_chunks * (4 + TAG_BYTES);
        let mut out = Vec::with_capacity(estimated_len);
        out.extend_from_slice(SVE1_MAGIC);
        out.push(FLAG_CHUNKED);
        out.extend_from_slice(&prefix);

        for (idx, chunk) in plaintext.chunks(CHUNK_SIZE).enumerate() {
            let chunk_index = u32::try_from(idx)
                .map_err(|_| VaultError::Crypto("Encrypted payload exceeds chunk limit.".into()))?;
            let is_final = idx + 1 == total_chunks;
            let mut nonce = [0_u8; NONCE_BYTES];
            nonce[..CHUNK_NONCE_PREFIX_BYTES].copy_from_slice(&prefix);
            nonce[CHUNK_NONCE_PREFIX_BYTES..].copy_from_slice(&chunk_index.to_be_bytes());

            full_aad.truncate(aad_base_len);
            full_aad.extend_from_slice(&chunk_index.to_be_bytes());
            full_aad.push(u8::from(is_final));

            let ct = cipher
                .encrypt(
                    Nonce::from_slice(&nonce),
                    Payload {
                        msg: chunk,
                        aad: &full_aad,
                    },
                )
                .map_err(|_| VaultError::Crypto("Failed to encrypt local data chunk.".into()))?;
            let ct_len = u32::try_from(ct.len())
                .map_err(|_| VaultError::Crypto("Encrypted chunk size overflow.".into()))?;
            out.extend_from_slice(&ct_len.to_be_bytes());
            out.extend_from_slice(&ct);
        }

        Ok(out)
    }

    fn decrypt(&self, domain: &str, aad: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, VaultError> {
        if ciphertext.len() < SVE1_MAGIC.len() + 1 || &ciphertext[..SVE1_MAGIC.len()] != SVE1_MAGIC
        {
            return Err(VaultError::InvalidCiphertext);
        }
        let flag = ciphertext[SVE1_MAGIC.len()];
        let body = &ciphertext[SVE1_MAGIC.len() + 1..];

        let subkey = self.derive_subkey(domain);
        let cipher = Aes256Gcm::new_from_slice(&*subkey)
            .map_err(|_| VaultError::Crypto("Failed to initialize AES-256-GCM cipher.".into()))?;

        match flag {
            FLAG_SINGLE_SHOT => {
                if body.len() < NONCE_BYTES + TAG_BYTES {
                    return Err(VaultError::InvalidCiphertext);
                }
                let (nonce, ct) = body.split_at(NONCE_BYTES);
                let full_aad = build_aad_prefix(FLAG_SINGLE_SHOT, domain, aad)?;
                cipher
                    .decrypt(
                        Nonce::from_slice(nonce),
                        Payload {
                            msg: ct,
                            aad: &full_aad,
                        },
                    )
                    .map_err(|_| VaultError::InvalidCiphertext)
            }
            FLAG_CHUNKED => {
                if body.len() <= CHUNK_NONCE_PREFIX_BYTES {
                    return Err(VaultError::InvalidCiphertext);
                }
                let (prefix, mut rest) = body.split_at(CHUNK_NONCE_PREFIX_BYTES);
                let mut full_aad = build_aad_prefix(FLAG_CHUNKED, domain, aad)?;
                let aad_base_len = full_aad.len();

                // Room for all of it: growing it would copy it again and again, and
                // leave each copy behind in memory.
                let mut plaintext = Vec::with_capacity(rest.len());
                let mut chunk_index: u32 = 0;

                while !rest.is_empty() {
                    if rest.len() < 4 {
                        return Err(VaultError::InvalidCiphertext);
                    }
                    let mut len_bytes = [0_u8; 4];
                    len_bytes.copy_from_slice(&rest[..4]);
                    let ct_len = usize::try_from(u32::from_be_bytes(len_bytes))
                        .map_err(|_| VaultError::InvalidCiphertext)?;
                    if !(TAG_BYTES..=CHUNK_SIZE + TAG_BYTES).contains(&ct_len)
                        || rest.len() < 4 + ct_len
                    {
                        return Err(VaultError::InvalidCiphertext);
                    }
                    let ct = &rest[4..4 + ct_len];
                    rest = &rest[4 + ct_len..];
                    // Finality is authenticated in AAD: truncation or trailing bytes both fail
                    // tag verification because `is_final` will disagree with the encrypted chunk.
                    let is_final = rest.is_empty();

                    let mut nonce = [0_u8; NONCE_BYTES];
                    nonce[..CHUNK_NONCE_PREFIX_BYTES].copy_from_slice(prefix);
                    nonce[CHUNK_NONCE_PREFIX_BYTES..].copy_from_slice(&chunk_index.to_be_bytes());

                    full_aad.truncate(aad_base_len);
                    full_aad.extend_from_slice(&chunk_index.to_be_bytes());
                    full_aad.push(u8::from(is_final));

                    let chunk_pt = cipher
                        .decrypt(
                            Nonce::from_slice(&nonce),
                            Payload {
                                msg: ct,
                                aad: &full_aad,
                            },
                        )
                        .map_err(|_| VaultError::InvalidCiphertext)?;
                    plaintext.extend_from_slice(&chunk_pt);

                    if !is_final {
                        chunk_index = chunk_index
                            .checked_add(1)
                            .ok_or(VaultError::InvalidCiphertext)?;
                    }
                }

                Ok(plaintext)
            }
            _ => Err(VaultError::InvalidCiphertext),
        }
    }
}

/// Argon2id parameters used when creating or rotating a passphrase slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VaultKdfParams {
    pub m_kib: u32,
    pub t_cost: u32,
    pub p_cost: u32,
}

impl Default for VaultKdfParams {
    fn default() -> Self {
        Self::production()
    }
}

impl VaultKdfParams {
    /// Production Argon2id parameters: 64 MiB memory, 3 iterations, 1 lane.
    #[must_use]
    pub const fn production() -> Self {
        Self {
            m_kib: DEFAULT_ARGON2_M_KIB,
            t_cost: DEFAULT_ARGON2_T_COST,
            p_cost: DEFAULT_ARGON2_P_COST,
        }
    }

    /// Custom Argon2id parameters. Enforces OWASP-aligned minimums and safe
    /// upper bounds in non-test builds; unit tests may supply smaller values.
    #[must_use]
    pub fn custom(m_kib: u32, t_cost: u32, p_cost: u32) -> Self {
        #[cfg(test)]
        let (min_m, min_t, min_p) = (8, 1, 1);
        #[cfg(not(test))]
        let (min_m, min_t, min_p) = (MIN_ARGON2_M_KIB, MIN_ARGON2_T_COST, MIN_ARGON2_P_COST);

        let p_clamped = p_cost.clamp(min_p, MAX_ARGON2_P_COST);
        // Argon2 requires m_cost >= 8 * p_cost.
        let m_floor = min_m.max(p_clamped.saturating_mul(8));
        Self {
            m_kib: m_kib.clamp(m_floor, MAX_ARGON2_M_KIB),
            t_cost: t_cost.clamp(min_t, MAX_ARGON2_T_COST),
            p_cost: p_clamped,
        }
    }
}

/// Lifecycle state persisted in `vault.json` so interrupted bulk migrations can
/// be detected and resumed cleanly on next launch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VaultMigrationState {
    #[default]
    Active,
    MigratingToEncrypted,
    MigratingToPlaintext,
}

/// Passphrase key-wrapping slot stored in `vault.json`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PassphraseSlot {
    pub salt_b64: String,
    #[serde(default = "default_argon2_m_kib")]
    pub argon2_m_kib: u32,
    #[serde(default = "default_argon2_t_cost")]
    pub argon2_t: u32,
    #[serde(default = "default_argon2_p_cost")]
    pub argon2_p: u32,
    pub nonce_b64: String,
    pub wrapped_dek_b64: String,
}

impl std::fmt::Debug for PassphraseSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PassphraseSlot")
            .field("argon2_m_kib", &self.argon2_m_kib)
            .field("argon2_t", &self.argon2_t)
            .field("argon2_p", &self.argon2_p)
            .field("salt_b64", &"…")
            .field("nonce_b64", &"…")
            .field("wrapped_dek_b64", &"…")
            .finish()
    }
}

/// Recovery-key wrapping slot stored in `vault.json`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoverySlot {
    pub salt_b64: String,
    pub nonce_b64: String,
    pub wrapped_dek_b64: String,
}

impl std::fmt::Debug for RecoverySlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RecoverySlot")
            .field("salt_b64", &"…")
            .field("nonce_b64", &"…")
            .field("wrapped_dek_b64", &"…")
            .finish()
    }
}

/// Optional OS-keychain auto-unlock wrapping slot stored in `vault.json`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeychainSlot {
    pub entry_id: String,
    pub nonce_b64: String,
    pub wrapped_dek_b64: String,
}

impl std::fmt::Debug for KeychainSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeychainSlot")
            .field("entry_id", &self.entry_id)
            .field("nonce_b64", &"…")
            .field("wrapped_dek_b64", &"…")
            .finish()
    }
}

/// Sentinel ciphertext verifying that an unwrapped DEK matches this vault.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyCheck {
    pub nonce_b64: String,
    pub ciphertext_b64: String,
}

impl std::fmt::Debug for KeyCheck {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeyCheck")
            .field("nonce_b64", &"…")
            .field("ciphertext_b64", &"…")
            .finish()
    }
}

/// On-disk local-encryption manifest (`vault.json`). Never contains plaintext
/// passphrases, recovery keys, or raw DEK/KEK bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultManifest {
    pub version: u32,
    pub state: VaultMigrationState,
    pub unlock_mode: UnlockMode,
    pub auto_lock: AutoLockDuration,
    pub passphrase_slot: PassphraseSlot,
    pub recovery_slot: Option<RecoverySlot>,
    pub keychain_slot: Option<KeychainSlot>,
    pub key_check: KeyCheck,
    pub encrypted_stores: Vec<String>,
}

/// Manifest and active cipher returned when a vault is unlocked.
pub type UnlockedVault = (VaultManifest, Arc<dyn VaultCipher>);

/// Sync manager for `vault.json` lifecycle, key wrapping/unwrapping, and OS
/// keychain integration.
#[derive(Clone)]
pub struct VaultManager {
    data_dir: PathBuf,
    keychain: Option<Arc<dyn CredentialStore>>,
    kdf_params: VaultKdfParams,
}

impl std::fmt::Debug for VaultManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VaultManager")
            .field("data_dir", &self.data_dir)
            .field("keychain_available", &self.keychain.is_some())
            .field("kdf_params", &self.kdf_params)
            .finish()
    }
}

impl VaultManager {
    /// Creates a new manager targeting `data_dir/vault.json`.
    ///
    /// Pass `keychain: None` in `SOVRA_DEV=1` launches so plaintext dev
    /// credential files are never used to hold vault keys.
    #[must_use]
    pub fn new(data_dir: PathBuf, keychain: Option<Arc<dyn CredentialStore>>) -> Self {
        Self {
            data_dir,
            keychain,
            kdf_params: VaultKdfParams::production(),
        }
    }

    /// Overrides the Argon2id parameters used for new or rotated passphrase
    /// slots. Non-test builds clamp values to at least the OWASP floor.
    #[must_use]
    pub fn with_kdf_params(mut self, m_kib: u32, t_cost: u32, p_cost: u32) -> Self {
        self.kdf_params = VaultKdfParams::custom(m_kib, t_cost, p_cost);
        self
    }

    #[must_use]
    pub fn manifest_path(&self) -> PathBuf {
        self.data_dir.join(MANIFEST_FILENAME)
    }

    #[must_use]
    pub fn exists(&self) -> bool {
        std::fs::symlink_metadata(self.manifest_path()).is_ok_and(|meta| meta.is_file())
    }

    #[must_use]
    pub fn keychain_available(&self) -> bool {
        self.keychain.is_some()
    }

    /// Loads `vault.json` if present, or returns `Ok(None)` when local
    /// encryption has not been enabled for this profile.
    pub fn load_manifest(&self) -> Result<Option<VaultManifest>, VaultError> {
        let path = self.manifest_path();
        match std::fs::symlink_metadata(&path) {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => {
                return Err(VaultError::Storage(
                    "Could not inspect the local encryption manifest.".into(),
                ));
            }
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_file() {
                    return Err(VaultError::Storage(
                        "The local encryption manifest must be a real file, not a link.".into(),
                    ));
                }
            }
        }
        let bytes = std::fs::read(&path).map_err(|_| {
            VaultError::Storage("Could not read the local encryption manifest.".into())
        })?;
        let manifest: VaultManifest = serde_json::from_slice(&bytes).map_err(|_| {
            VaultError::Storage("The local encryption manifest could not be parsed.".into())
        })?;
        if manifest.version != VAULT_MANIFEST_VERSION {
            return Err(VaultError::Storage(
                "This local encryption vault was created by a newer version of Sovra.".into(),
            ));
        }
        validate_manifest_kdf(&manifest.passphrase_slot)?;
        Ok(Some(manifest))
    }

    /// Creates a new local vault, persists `vault.json` atomically with
    /// owner-only permissions, and returns `(manifest, cipher, recovery_key)`.
    pub fn create_vault(
        &self,
        passphrase: &str,
        unlock_mode: UnlockMode,
        auto_lock: AutoLockDuration,
        state: VaultMigrationState,
    ) -> Result<(VaultManifest, Arc<dyn VaultCipher>, String), VaultError> {
        validate_passphrase(passphrase)?;
        if unlock_mode == UnlockMode::OsKeychainAutoUnlock && self.keychain.is_none() {
            return Err(VaultError::Unavailable(
                "OS keychain auto-unlock is not available in this session. Choose passphrase-every-launch instead."
                    .into(),
            ));
        }

        ensure_private_data_dir(&self.data_dir)?;

        let dek = random_secret::<KEY_BYTES>()?;
        let passphrase_slot = wrap_dek_with_passphrase(&dek, passphrase, self.kdf_params)?;
        let (recovery_slot, recovery_key) = create_recovery_slot(&dek)?;
        let keychain_slot = if unlock_mode == UnlockMode::OsKeychainAutoUnlock {
            Some(self.create_keychain_slot(&dek)?)
        } else {
            None
        };
        let key_check = build_key_check(&dek)?;

        let manifest = VaultManifest {
            version: VAULT_MANIFEST_VERSION,
            state,
            unlock_mode,
            auto_lock,
            passphrase_slot,
            recovery_slot: Some(recovery_slot),
            keychain_slot: keychain_slot.clone(),
            key_check,
            encrypted_stores: default_encrypted_store_labels(),
        };

        if let Err(err) = self.write_manifest_atomic(&manifest) {
            if let (Some(kc), Some(slot)) = (&self.keychain, &keychain_slot) {
                let _ = kc.delete(&slot.entry_id);
            }
            return Err(err);
        }

        let cipher: Arc<dyn VaultCipher> = Arc::new(AesGcmVaultCipher::from_zeroizing(dek));
        Ok((manifest, cipher, recovery_key))
    }

    /// Updates the persisted migration state in `vault.json` atomically.
    pub fn set_migration_state(
        &self,
        state: VaultMigrationState,
    ) -> Result<VaultManifest, VaultError> {
        let mut manifest = self.require_manifest()?;
        manifest.state = state;
        self.write_manifest_atomic(&manifest)?;
        Ok(manifest)
    }

    /// Verifies `passphrase`, unwraps the DEK, checks `key_check`, and returns
    /// the active cipher.
    pub fn unlock_with_passphrase(
        &self,
        passphrase: &str,
    ) -> Result<(VaultManifest, Arc<dyn VaultCipher>), VaultError> {
        let manifest = self.require_manifest()?;
        let dek = unwrap_dek_with_passphrase(&manifest.passphrase_slot, passphrase)?;
        verify_key_check(&dek, &manifest.key_check)?;
        let cipher: Arc<dyn VaultCipher> = Arc::new(AesGcmVaultCipher::from_zeroizing(dek));
        Ok((manifest, cipher))
    }

    /// Verifies `recovery_key`, validates `new_passphrase`, re-wraps the
    /// passphrase slot (and updates the keychain slot when auto-unlock is
    /// enabled and available), persists `vault.json` atomically, and returns
    /// the active cipher.
    pub fn unlock_with_recovery_key(
        &self,
        recovery_key: &str,
        new_passphrase: &str,
    ) -> Result<(VaultManifest, Arc<dyn VaultCipher>), VaultError> {
        let mut manifest = self.require_manifest()?;
        let recovery_slot = manifest
            .recovery_slot
            .as_ref()
            .ok_or(VaultError::WrongRecoveryKey)?;
        let dek = unwrap_dek_with_recovery_key(recovery_slot, recovery_key)?;
        verify_key_check(&dek, &manifest.key_check)?;
        validate_passphrase(new_passphrase)?;

        manifest.passphrase_slot = wrap_dek_with_passphrase(&dek, new_passphrase, self.kdf_params)?;
        if manifest.unlock_mode == UnlockMode::OsKeychainAutoUnlock && self.keychain.is_some() {
            manifest.keychain_slot = Some(self.create_keychain_slot(&dek)?);
        }
        self.write_manifest_atomic(&manifest)?;

        let cipher: Arc<dyn VaultCipher> = Arc::new(AesGcmVaultCipher::from_zeroizing(dek));
        Ok((manifest, cipher))
    }

    /// Attempts automatic unlock via the OS keychain slot. Returns `Ok(None)`
    /// when no vault exists, auto-unlock is off, the keychain is unavailable,
    /// or the keychain entry is missing/unusable (caller falls back to
    /// passphrase entry).
    pub fn try_unlock_with_keychain(&self) -> Result<Option<UnlockedVault>, VaultError> {
        let Some(manifest) = self.load_manifest()? else {
            return Ok(None);
        };
        if manifest.unlock_mode != UnlockMode::OsKeychainAutoUnlock {
            return Ok(None);
        }
        let (Some(slot), Some(keychain)) = (&manifest.keychain_slot, &self.keychain) else {
            return Ok(None);
        };
        let Ok(mut secret) = keychain.get(&slot.entry_id) else {
            return Ok(None);
        };
        if secret.0.is_empty() {
            return Ok(None);
        }
        let decoded = Zeroizing::new(if let Ok(bytes) = BASE64.decode(secret.0.as_bytes()) {
            bytes
        } else {
            secret.0.zeroize();
            return Ok(None);
        });
        secret.0.zeroize();
        let Ok(kek_bytes) = <[u8; KEY_BYTES]>::try_from(decoded.as_slice()) else {
            return Ok(None);
        };
        let kek = Zeroizing::new(kek_bytes);
        let Ok(dek) = unwrap_dek_with_kek(
            &kek,
            &slot.nonce_b64,
            &slot.wrapped_dek_b64,
            KEYCHAIN_WRAP_AAD,
            VaultError::InvalidCiphertext,
        ) else {
            return Ok(None);
        };
        if verify_key_check(&dek, &manifest.key_check).is_err() {
            return Ok(None);
        }
        let cipher: Arc<dyn VaultCipher> = Arc::new(AesGcmVaultCipher::from_zeroizing(dek));
        Ok(Some((manifest, cipher)))
    }

    /// Re-wraps the DEK under `new_passphrase` after verifying
    /// `current_passphrase`. Does not re-encrypt stored data.
    pub fn change_passphrase(
        &self,
        current_passphrase: &str,
        new_passphrase: &str,
    ) -> Result<VaultManifest, VaultError> {
        let mut manifest = self.require_manifest()?;
        let dek = unwrap_dek_with_passphrase(&manifest.passphrase_slot, current_passphrase)?;
        verify_key_check(&dek, &manifest.key_check)?;
        validate_passphrase(new_passphrase)?;

        manifest.passphrase_slot = wrap_dek_with_passphrase(&dek, new_passphrase, self.kdf_params)?;
        self.write_manifest_atomic(&manifest)?;
        Ok(manifest)
    }

    /// Switches between passphrase-every-launch and OS-keychain auto-unlock,
    /// requiring `current_passphrase` to authorize the change.
    pub fn set_unlock_mode(
        &self,
        current_passphrase: &str,
        unlock_mode: UnlockMode,
    ) -> Result<VaultManifest, VaultError> {
        let mut manifest = self.require_manifest()?;
        let dek = unwrap_dek_with_passphrase(&manifest.passphrase_slot, current_passphrase)?;
        verify_key_check(&dek, &manifest.key_check)?;

        match unlock_mode {
            UnlockMode::OsKeychainAutoUnlock => {
                if self.keychain.is_none() {
                    return Err(VaultError::Unavailable(
                        "OS keychain auto-unlock is not available in this session.".into(),
                    ));
                }
                let had_slot = manifest.keychain_slot.is_some();
                let new_slot = self.create_keychain_slot(&dek)?;
                manifest.unlock_mode = UnlockMode::OsKeychainAutoUnlock;
                manifest.keychain_slot = Some(new_slot.clone());
                if let Err(err) = self.write_manifest_atomic(&manifest) {
                    if !had_slot && let Some(kc) = &self.keychain {
                        let _ = kc.delete(&new_slot.entry_id);
                    }
                    return Err(err);
                }
            }
            UnlockMode::PassphraseEveryLaunch => {
                let old_slot = manifest.keychain_slot.take();
                manifest.unlock_mode = UnlockMode::PassphraseEveryLaunch;
                self.write_manifest_atomic(&manifest)?;
                if let (Some(kc), Some(slot)) = (&self.keychain, old_slot) {
                    let _ = kc.delete(&slot.entry_id);
                }
            }
        }
        Ok(manifest)
    }

    /// Updates the idle auto-lock duration in `vault.json`.
    pub fn set_auto_lock(&self, auto_lock: AutoLockDuration) -> Result<VaultManifest, VaultError> {
        let mut manifest = self.require_manifest()?;
        manifest.auto_lock = auto_lock;
        self.write_manifest_atomic(&manifest)?;
        Ok(manifest)
    }

    /// Generates a new recovery key, replacing any previous recovery slot so
    /// the old recovery key can no longer unlock the vault.
    pub fn regenerate_recovery_key(
        &self,
        current_passphrase: &str,
    ) -> Result<(VaultManifest, String), VaultError> {
        let mut manifest = self.require_manifest()?;
        let dek = unwrap_dek_with_passphrase(&manifest.passphrase_slot, current_passphrase)?;
        verify_key_check(&dek, &manifest.key_check)?;

        let (recovery_slot, recovery_key) = create_recovery_slot(&dek)?;
        manifest.recovery_slot = Some(recovery_slot);
        self.write_manifest_atomic(&manifest)?;
        Ok((manifest, recovery_key))
    }

    /// Checks whether `passphrase` unlocks the current vault without returning
    /// the DEK.
    pub fn verify_passphrase(&self, passphrase: &str) -> Result<(), VaultError> {
        let manifest = self.require_manifest()?;
        let dek = unwrap_dek_with_passphrase(&manifest.passphrase_slot, passphrase)?;
        verify_key_check(&dek, &manifest.key_check)
    }

    /// Deletes the OS keychain entry (if present) and removes `vault.json`.
    pub fn remove_vault(&self) -> Result<(), VaultError> {
        if let Some(kc) = &self.keychain {
            if let Ok(Some(manifest)) = self.load_manifest()
                && let Some(slot) = manifest.keychain_slot
            {
                let _ = kc.delete(&slot.entry_id);
            }
            let _ = kc.delete(&self.keychain_entry_id());
        }
        match std::fs::remove_file(self.manifest_path()) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err(VaultError::Storage(
                "Could not remove the local encryption manifest.".into(),
            )),
        }
    }

    /// Builds the UI/runtime [`VaultStatus`] snapshot from an optional loaded
    /// manifest and lock state.
    #[must_use]
    pub fn status_from(&self, manifest: Option<&VaultManifest>, locked: bool) -> VaultStatus {
        match manifest {
            Some(manifest) => VaultStatus {
                loaded: true,
                enabled: true,
                locked,
                unlock_mode: manifest.unlock_mode,
                auto_lock: manifest.auto_lock,
                has_recovery_key: manifest.recovery_slot.is_some(),
                keychain_available: self.keychain_available(),
                busy: false,
                error: None,
                notice: None,
                pending_recovery_key: None,
                encrypted_stores: if manifest.encrypted_stores.is_empty() {
                    default_encrypted_store_labels()
                } else {
                    manifest.encrypted_stores.clone()
                },
                outside_boundary: default_outside_boundary_labels(),
            },
            None => VaultStatus {
                loaded: true,
                enabled: false,
                locked: false,
                unlock_mode: UnlockMode::default(),
                auto_lock: AutoLockDuration::default(),
                has_recovery_key: false,
                keychain_available: self.keychain_available(),
                busy: false,
                error: None,
                notice: None,
                pending_recovery_key: None,
                encrypted_stores: default_encrypted_store_labels(),
                outside_boundary: default_outside_boundary_labels(),
            },
        }
    }

    fn require_manifest(&self) -> Result<VaultManifest, VaultError> {
        self.load_manifest()?
            .ok_or_else(|| VaultError::Unavailable("Local encryption is not enabled.".into()))
    }

    fn keychain_entry_id(&self) -> String {
        let canonical =
            std::fs::canonicalize(&self.data_dir).unwrap_or_else(|_| self.data_dir.clone());
        let canonical_str = canonical.to_string_lossy();
        let hex = blake3::hash(canonical_str.as_bytes()).to_hex();
        format!("local-vault-kek-{}", &hex[..16])
    }

    fn create_keychain_slot(&self, dek: &[u8; KEY_BYTES]) -> Result<KeychainSlot, VaultError> {
        let keychain = self.keychain.as_ref().ok_or_else(|| {
            VaultError::Unavailable(
                "OS keychain auto-unlock is not available in this session.".into(),
            )
        })?;
        let entry_id = self.keychain_entry_id();
        let kek = random_secret::<KEY_BYTES>()?;
        let mut encoded_kek = ModelSecret(BASE64.encode(*kek));
        let store_res = keychain.set(&entry_id, &encoded_kek);
        encoded_kek.0.zeroize();
        store_res.map_err(|err| VaultError::Storage(err.0))?;

        let (nonce_b64, wrapped_dek_b64) = wrap_dek_with_kek(&kek, dek, KEYCHAIN_WRAP_AAD)?;
        Ok(KeychainSlot {
            entry_id,
            nonce_b64,
            wrapped_dek_b64,
        })
    }

    fn write_manifest_atomic(&self, manifest: &VaultManifest) -> Result<(), VaultError> {
        ensure_private_data_dir(&self.data_dir)?;
        let path = self.manifest_path();
        if std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return Err(VaultError::Storage(
                "The local encryption manifest must be a real file, not a link.".into(),
            ));
        }

        let bytes = serde_json::to_vec_pretty(manifest).map_err(|_| {
            VaultError::Storage("Could not serialize the local encryption manifest.".into())
        })?;

        let temporary = path.with_extension("json.tmp");
        if std::fs::symlink_metadata(&temporary).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return Err(VaultError::Storage(
                "Temporary manifest path must not be a symbolic link.".into(),
            ));
        }

        let write = || -> std::io::Result<()> {
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt as _;
                options.mode(0o600);
            }
            {
                let mut file = options.open(&temporary)?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt as _;
                    file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
                }
                file.write_all(&bytes)?;
                file.sync_all()?;
            }
            #[cfg(windows)]
            {
                crate::owner_dacl::apply_owner_only_dacl(&temporary)
                    .map_err(std::io::Error::other)?;
            }
            std::fs::rename(&temporary, &path)?;
            #[cfg(unix)]
            if let Ok(dir) = std::fs::File::open(&self.data_dir) {
                let _ = dir.sync_all();
            }
            Ok(())
        };

        write().map_err(|_| {
            let _ = std::fs::remove_file(&temporary);
            VaultError::Storage(
                "Could not save the local encryption manifest. Existing settings were preserved."
                    .into(),
            )
        })
    }
}

const fn default_argon2_m_kib() -> u32 {
    DEFAULT_ARGON2_M_KIB
}

const fn default_argon2_t_cost() -> u32 {
    DEFAULT_ARGON2_T_COST
}

const fn default_argon2_p_cost() -> u32 {
    DEFAULT_ARGON2_P_COST
}

fn ensure_private_data_dir(dir: &Path) -> Result<(), VaultError> {
    if std::fs::symlink_metadata(dir).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err(VaultError::Storage(
            "The local encryption directory must be a real folder, not a link.".into(),
        ));
    }
    std::fs::create_dir_all(dir)
        .map_err(|_| VaultError::Storage("Could not create the local encryption directory.".into()))
}

fn validate_passphrase(passphrase: &str) -> Result<(), VaultError> {
    if passphrase.trim().is_empty() || passphrase.chars().count() < MIN_VAULT_PASSPHRASE_CHARS {
        return Err(VaultError::Unavailable(format!(
            "Choose a passphrase of at least {MIN_VAULT_PASSPHRASE_CHARS} characters."
        )));
    }
    Ok(())
}

fn validate_manifest_kdf(slot: &PassphraseSlot) -> Result<(), VaultError> {
    if slot.argon2_p == 0
        || slot.argon2_p > MAX_ARGON2_P_COST
        || slot.argon2_t == 0
        || slot.argon2_t > MAX_ARGON2_T_COST
        || slot.argon2_m_kib < slot.argon2_p.saturating_mul(8)
        || slot.argon2_m_kib > MAX_ARGON2_M_KIB
    {
        return Err(VaultError::Storage(
            "Invalid Argon2id parameters in the local encryption manifest.".into(),
        ));
    }
    Ok(())
}

fn derive_domain_subkey(dek: &[u8; KEY_BYTES], domain: &str) -> Zeroizing<[u8; KEY_BYTES]> {
    let context = format!("sovra-local-v1:{domain}");
    Zeroizing::new(blake3::derive_key(&context, dek))
}

fn build_aad_prefix(flag: u8, domain: &str, aad: &[u8]) -> Result<Vec<u8>, VaultError> {
    let domain_len = u32::try_from(domain.len())
        .map_err(|_| VaultError::Crypto("Encryption domain is too long.".into()))?;
    let aad_len = u32::try_from(aad.len())
        .map_err(|_| VaultError::Crypto("Associated data is too long.".into()))?;
    let mut out = Vec::with_capacity(SVE1_MAGIC.len() + 1 + 4 + domain.len() + 4 + aad.len() + 5);
    out.extend_from_slice(SVE1_MAGIC);
    out.push(flag);
    out.extend_from_slice(&domain_len.to_be_bytes());
    out.extend_from_slice(domain.as_bytes());
    out.extend_from_slice(&aad_len.to_be_bytes());
    out.extend_from_slice(aad);
    Ok(out)
}

fn random_bytes<const N: usize>() -> Result<[u8; N], VaultError> {
    let mut out = [0_u8; N];
    getrandom::fill(&mut out)
        .map_err(|_| VaultError::Crypto("OS random number generator failed.".into()))?;
    Ok(out)
}

fn random_secret<const N: usize>() -> Result<Zeroizing<[u8; N]>, VaultError> {
    let mut out = Zeroizing::new([0_u8; N]);
    getrandom::fill(&mut *out)
        .map_err(|_| VaultError::Crypto("OS random number generator failed.".into()))?;
    Ok(out)
}

fn derive_passphrase_kek(
    passphrase: &str,
    salt: &[u8],
    m_kib: u32,
    t_cost: u32,
    p_cost: u32,
) -> Result<Zeroizing<[u8; KEY_BYTES]>, VaultError> {
    let params = Params::new(m_kib, t_cost, p_cost, Some(KEY_BYTES))
        .map_err(|_| VaultError::Crypto("Invalid Argon2id key derivation parameters.".into()))?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut kek = Zeroizing::new([0_u8; KEY_BYTES]);
    argon2
        .hash_password_into(passphrase.as_bytes(), salt, &mut *kek)
        .map_err(|_| VaultError::Crypto("Argon2id key derivation failed.".into()))?;
    Ok(kek)
}

fn derive_recovery_kek(
    raw_key: &[u8; RECOVERY_KEY_BYTES],
    salt: &[u8; SALT_BYTES],
) -> Zeroizing<[u8; KEY_BYTES]> {
    let mut salted = Zeroizing::new([0_u8; SALT_BYTES + RECOVERY_KEY_BYTES]);
    salted[..SALT_BYTES].copy_from_slice(salt);
    salted[SALT_BYTES..].copy_from_slice(raw_key);
    Zeroizing::new(blake3::derive_key(RECOVERY_KEK_CONTEXT, &*salted))
}

fn wrap_dek_with_kek(
    kek: &[u8; KEY_BYTES],
    dek: &[u8; KEY_BYTES],
    aad: &[u8],
) -> Result<(String, String), VaultError> {
    let cipher = Aes256Gcm::new_from_slice(kek)
        .map_err(|_| VaultError::Crypto("Failed to initialize key-wrapping cipher.".into()))?;
    let nonce = random_bytes::<NONCE_BYTES>()?;
    let wrapped = cipher
        .encrypt(Nonce::from_slice(&nonce), Payload { msg: dek, aad })
        .map_err(|_| VaultError::Crypto("Failed to wrap vault key.".into()))?;
    Ok((BASE64.encode(nonce), BASE64.encode(wrapped)))
}

fn unwrap_dek_with_kek(
    kek: &[u8; KEY_BYTES],
    nonce_b64: &str,
    wrapped_dek_b64: &str,
    aad: &[u8],
    mismatch_error: VaultError,
) -> Result<Zeroizing<[u8; KEY_BYTES]>, VaultError> {
    let nonce_bytes = BASE64
        .decode(nonce_b64.as_bytes())
        .map_err(|_| VaultError::InvalidCiphertext)?;
    let nonce = <[u8; NONCE_BYTES]>::try_from(nonce_bytes.as_slice())
        .map_err(|_| VaultError::InvalidCiphertext)?;
    let wrapped = BASE64
        .decode(wrapped_dek_b64.as_bytes())
        .map_err(|_| VaultError::InvalidCiphertext)?;
    let cipher = Aes256Gcm::new_from_slice(kek)
        .map_err(|_| VaultError::Crypto("Failed to initialize key-wrapping cipher.".into()))?;
    let unwrapped = Zeroizing::new(
        cipher
            .decrypt(Nonce::from_slice(&nonce), Payload { msg: &wrapped, aad })
            .map_err(|_| mismatch_error)?,
    );
    let dek_bytes = <[u8; KEY_BYTES]>::try_from(unwrapped.as_slice())
        .map_err(|_| VaultError::InvalidCiphertext)?;
    Ok(Zeroizing::new(dek_bytes))
}

fn wrap_dek_with_passphrase(
    dek: &[u8; KEY_BYTES],
    passphrase: &str,
    params: VaultKdfParams,
) -> Result<PassphraseSlot, VaultError> {
    let salt = random_bytes::<SALT_BYTES>()?;
    let kek = derive_passphrase_kek(
        passphrase,
        &salt,
        params.m_kib,
        params.t_cost,
        params.p_cost,
    )?;
    let (nonce_b64, wrapped_dek_b64) = wrap_dek_with_kek(&kek, dek, PASSPHRASE_WRAP_AAD)?;
    Ok(PassphraseSlot {
        salt_b64: BASE64.encode(salt),
        argon2_m_kib: params.m_kib,
        argon2_t: params.t_cost,
        argon2_p: params.p_cost,
        nonce_b64,
        wrapped_dek_b64,
    })
}

fn unwrap_dek_with_passphrase(
    slot: &PassphraseSlot,
    passphrase: &str,
) -> Result<Zeroizing<[u8; KEY_BYTES]>, VaultError> {
    let salt = BASE64
        .decode(slot.salt_b64.as_bytes())
        .map_err(|_| VaultError::InvalidCiphertext)?;
    let kek = derive_passphrase_kek(
        passphrase,
        &salt,
        slot.argon2_m_kib,
        slot.argon2_t,
        slot.argon2_p,
    )?;
    unwrap_dek_with_kek(
        &kek,
        &slot.nonce_b64,
        &slot.wrapped_dek_b64,
        PASSPHRASE_WRAP_AAD,
        VaultError::WrongPassphrase,
    )
}

fn create_recovery_slot(dek: &[u8; KEY_BYTES]) -> Result<(RecoverySlot, String), VaultError> {
    let raw_key = random_secret::<RECOVERY_KEY_BYTES>()?;
    let salt = random_bytes::<SALT_BYTES>()?;
    let kek = derive_recovery_kek(&raw_key, &salt);
    let (nonce_b64, wrapped_dek_b64) = wrap_dek_with_kek(&kek, dek, RECOVERY_WRAP_AAD)?;
    let formatted = format_recovery_key(&raw_key);
    Ok((
        RecoverySlot {
            salt_b64: BASE64.encode(salt),
            nonce_b64,
            wrapped_dek_b64,
        },
        formatted,
    ))
}

fn unwrap_dek_with_recovery_key(
    slot: &RecoverySlot,
    recovery_key: &str,
) -> Result<Zeroizing<[u8; KEY_BYTES]>, VaultError> {
    let raw_key = Zeroizing::new(parse_recovery_key(recovery_key)?);
    let salt_vec = BASE64
        .decode(slot.salt_b64.as_bytes())
        .map_err(|_| VaultError::InvalidCiphertext)?;
    let salt = <[u8; SALT_BYTES]>::try_from(salt_vec.as_slice())
        .map_err(|_| VaultError::InvalidCiphertext)?;
    let kek = derive_recovery_kek(&raw_key, &salt);
    unwrap_dek_with_kek(
        &kek,
        &slot.nonce_b64,
        &slot.wrapped_dek_b64,
        RECOVERY_WRAP_AAD,
        VaultError::WrongRecoveryKey,
    )
}

fn build_key_check(dek: &[u8; KEY_BYTES]) -> Result<KeyCheck, VaultError> {
    let subkey = derive_domain_subkey(dek, KEY_CHECK_DOMAIN);
    let cipher = Aes256Gcm::new_from_slice(&*subkey)
        .map_err(|_| VaultError::Crypto("Failed to initialize key-check cipher.".into()))?;
    let nonce = random_bytes::<NONCE_BYTES>()?;
    let ct = cipher
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: KEY_CHECK_PLAINTEXT,
                aad: KEY_CHECK_AAD,
            },
        )
        .map_err(|_| VaultError::Crypto("Failed to generate vault key check.".into()))?;
    Ok(KeyCheck {
        nonce_b64: BASE64.encode(nonce),
        ciphertext_b64: BASE64.encode(ct),
    })
}

fn verify_key_check(dek: &[u8; KEY_BYTES], key_check: &KeyCheck) -> Result<(), VaultError> {
    let nonce_bytes = BASE64
        .decode(key_check.nonce_b64.as_bytes())
        .map_err(|_| VaultError::InvalidCiphertext)?;
    let nonce = <[u8; NONCE_BYTES]>::try_from(nonce_bytes.as_slice())
        .map_err(|_| VaultError::InvalidCiphertext)?;
    let ct = BASE64
        .decode(key_check.ciphertext_b64.as_bytes())
        .map_err(|_| VaultError::InvalidCiphertext)?;
    let subkey = derive_domain_subkey(dek, KEY_CHECK_DOMAIN);
    let cipher = Aes256Gcm::new_from_slice(&*subkey)
        .map_err(|_| VaultError::Crypto("Failed to initialize key-check cipher.".into()))?;
    let pt = cipher
        .decrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: &ct,
                aad: KEY_CHECK_AAD,
            },
        )
        .map_err(|_| VaultError::InvalidCiphertext)?;
    if pt.as_slice() != KEY_CHECK_PLAINTEXT {
        return Err(VaultError::InvalidCiphertext);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use sovra_core::models::ModelError;
    use sovra_core::vault::is_encrypted_blob;

    use super::*;

    #[derive(Default)]
    struct MemoryKeychain(Mutex<BTreeMap<String, ModelSecret>>);

    impl MemoryKeychain {
        fn len(&self) -> usize {
            self.0.lock().unwrap().len()
        }
    }

    impl CredentialStore for MemoryKeychain {
        fn get(&self, id: &str) -> Result<ModelSecret, ModelError> {
            Ok(self.0.lock().unwrap().get(id).cloned().unwrap_or_default())
        }
        fn set(&self, id: &str, secret: &ModelSecret) -> Result<(), ModelError> {
            self.0.lock().unwrap().insert(id.into(), secret.clone());
            Ok(())
        }
        fn delete(&self, id: &str) -> Result<(), ModelError> {
            self.0.lock().unwrap().remove(id);
            Ok(())
        }
    }

    fn temp_dir(name: &str) -> PathBuf {
        use std::fmt::Write as _;
        let mut suffix = [0_u8; 6];
        getrandom::fill(&mut suffix).unwrap();
        let mut hex = String::with_capacity(suffix.len() * 2);
        for b in suffix {
            let _ = write!(&mut hex, "{b:02x}");
        }
        let dir = std::env::temp_dir().join(format!("sovra-vault-test-{name}-{hex}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn single_shot_and_chunked_round_trip_and_tamper_resistance() {
        let cipher = AesGcmVaultCipher::new([0x42; KEY_BYTES]);
        assert_eq!(format!("{cipher:?}"), "AesGcmVaultCipher { .. }");

        // Empty, small, and exact 64 KiB boundary all use single-shot (0x01).
        for size in [0_usize, 1, 37, CHUNK_SIZE] {
            let plaintext: Vec<u8> = (0..size).map(|i| u8::try_from(i % 251).unwrap()).collect();
            let ct = cipher
                .encrypt("chat/messages", b"row-1", &plaintext)
                .unwrap();
            assert!(is_encrypted_blob(&ct));
            assert_eq!(ct[4], FLAG_SINGLE_SHOT);
            let pt = cipher.decrypt("chat/messages", b"row-1", &ct).unwrap();
            assert_eq!(pt, plaintext);

            // Wrong domain or wrong AAD rejected.
            assert_eq!(
                cipher.decrypt("chat/other", b"row-1", &ct),
                Err(VaultError::InvalidCiphertext)
            );
            assert_eq!(
                cipher.decrypt("chat/messages", b"row-2", &ct),
                Err(VaultError::InvalidCiphertext)
            );

            // Tampering nonce or ciphertext rejected.
            let mut bad_nonce = ct.clone();
            bad_nonce[5] ^= 0x01;
            assert_eq!(
                cipher.decrypt("chat/messages", b"row-1", &bad_nonce),
                Err(VaultError::InvalidCiphertext)
            );
            let mut bad_ct = ct.clone();
            let last = bad_ct.len() - 1;
            bad_ct[last] ^= 0x80;
            assert_eq!(
                cipher.decrypt("chat/messages", b"row-1", &bad_ct),
                Err(VaultError::InvalidCiphertext)
            );

            // Trailing byte rejected.
            let mut trailing = ct.clone();
            trailing.push(0x00);
            assert_eq!(
                cipher.decrypt("chat/messages", b"row-1", &trailing),
                Err(VaultError::InvalidCiphertext)
            );
        }

        // Chunked payload (> 64 KiB, 150 KiB = 3 chunks).
        let big: Vec<u8> = (0_usize..150 * 1024)
            .map(|i| u8::try_from((i * 7 + 13) % 256).unwrap())
            .collect();
        let ct = cipher.encrypt("files/blobs", b"blob-99", &big).unwrap();
        assert!(is_encrypted_blob(&ct));
        assert_eq!(ct[4], FLAG_CHUNKED);
        assert_eq!(cipher.decrypt("files/blobs", b"blob-99", &ct).unwrap(), big);

        // Wrong domain / AAD / key rejected.
        assert_eq!(
            cipher.decrypt("files/other", b"blob-99", &ct),
            Err(VaultError::InvalidCiphertext)
        );
        assert_eq!(
            cipher.decrypt("files/blobs", b"blob-100", &ct),
            Err(VaultError::InvalidCiphertext)
        );
        let other_cipher = AesGcmVaultCipher::new([0x99; KEY_BYTES]);
        assert_eq!(
            other_cipher.decrypt("files/blobs", b"blob-99", &ct),
            Err(VaultError::InvalidCiphertext)
        );

        // Trailing bytes after final chunk rejected.
        let mut with_trailing = ct.clone();
        with_trailing.push(0xAA);
        assert_eq!(
            cipher.decrypt("files/blobs", b"blob-99", &with_trailing),
            Err(VaultError::InvalidCiphertext)
        );

        // Parse chunk frames to test truncation and reordering.
        let header_len = SVE1_MAGIC.len() + 1 + CHUNK_NONCE_PREFIX_BYTES;
        let mut frames: Vec<&[u8]> = Vec::new();
        let mut cursor = &ct[header_len..];
        while !cursor.is_empty() {
            let len = u32::from_be_bytes(cursor[..4].try_into().unwrap()) as usize;
            frames.push(&cursor[..4 + len]);
            cursor = &cursor[4 + len..];
        }
        assert_eq!(frames.len(), 3);

        // Truncated (missing final chunk) rejected.
        let mut truncated = ct[..header_len].to_vec();
        truncated.extend_from_slice(frames[0]);
        truncated.extend_from_slice(frames[1]);
        assert_eq!(
            cipher.decrypt("files/blobs", b"blob-99", &truncated),
            Err(VaultError::InvalidCiphertext)
        );

        // Reordered chunks rejected.
        let mut reordered = ct[..header_len].to_vec();
        reordered.extend_from_slice(frames[1]);
        reordered.extend_from_slice(frames[0]);
        reordered.extend_from_slice(frames[2]);
        assert_eq!(
            cipher.decrypt("files/blobs", b"blob-99", &reordered),
            Err(VaultError::InvalidCiphertext)
        );

        // Duplicate chunk appended after final chunk rejected.
        let mut extra_chunk = ct.clone();
        extra_chunk.extend_from_slice(frames[2]);
        assert_eq!(
            cipher.decrypt("files/blobs", b"blob-99", &extra_chunk),
            Err(VaultError::InvalidCiphertext)
        );

        // Empty chunked stream (0 chunks) rejected.
        assert_eq!(
            cipher.decrypt("files/blobs", b"blob-99", &ct[..header_len]),
            Err(VaultError::InvalidCiphertext)
        );
    }

    #[test]
    fn production_argon2id_params_create_and_unlock() {
        let dir = temp_dir("prod-kdf");
        let manager = VaultManager::new(dir.clone(), None);
        let passphrase = "correct horse battery staple";
        let (manifest, cipher, _recovery) = manager
            .create_vault(
                passphrase,
                UnlockMode::PassphraseEveryLaunch,
                AutoLockDuration::Minutes30,
                VaultMigrationState::Active,
            )
            .unwrap();
        assert_eq!(manifest.passphrase_slot.argon2_m_kib, DEFAULT_ARGON2_M_KIB);
        assert_eq!(manifest.passphrase_slot.argon2_t, DEFAULT_ARGON2_T_COST);
        assert_eq!(manifest.passphrase_slot.argon2_p, DEFAULT_ARGON2_P_COST);

        let ct = cipher.encrypt("test", b"aad", b"hello vault").unwrap();
        let (loaded, unlocked) = manager.unlock_with_passphrase(passphrase).unwrap();
        assert_eq!(loaded, manifest);
        assert_eq!(
            unlocked.decrypt("test", b"aad", &ct).unwrap(),
            b"hello vault"
        );

        // Debug redacts secrets.
        let dbg = format!("{manifest:?}");
        assert!(!dbg.contains(&manifest.passphrase_slot.wrapped_dek_b64));
        assert!(!dbg.contains(passphrase));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(manager.manifest_path())
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }

        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn full_vault_lifecycle_with_fast_kdf_and_keychain() {
        let dir = temp_dir("lifecycle");
        let keychain = Arc::new(MemoryKeychain::default());
        let manager =
            VaultManager::new(dir.clone(), Some(keychain.clone())).with_kdf_params(64, 1, 1);

        assert!(!manager.exists());
        assert!(manager.load_manifest().unwrap().is_none());
        assert!(manager.keychain_available());

        // Short passphrase rejected.
        assert!(matches!(
            manager.create_vault(
                "too-short",
                UnlockMode::PassphraseEveryLaunch,
                AutoLockDuration::Off,
                VaultMigrationState::Active,
            ),
            Err(VaultError::Unavailable(_))
        ));

        // Create vault in MigratingToEncrypted state, then transition to Active.
        let pass1 = "first vault passphrase 123";
        let (manifest, cipher1, recovery1) = manager
            .create_vault(
                pass1,
                UnlockMode::PassphraseEveryLaunch,
                AutoLockDuration::Off,
                VaultMigrationState::MigratingToEncrypted,
            )
            .unwrap();
        assert!(manager.exists());
        assert_eq!(manifest.state, VaultMigrationState::MigratingToEncrypted);
        assert_eq!(keychain.len(), 0);

        let active = manager
            .set_migration_state(VaultMigrationState::Active)
            .unwrap();
        assert_eq!(active.state, VaultMigrationState::Active);

        // Encrypt a payload with the original DEK so we verify DEK stays identical across rotations.
        let sample = cipher1
            .encrypt("memory/db", b"doc-1", b"precious note")
            .unwrap();

        // Wrong passphrase fails cleanly.
        assert!(matches!(
            manager.unlock_with_passphrase("wrong passphrase 999"),
            Err(VaultError::WrongPassphrase)
        ));
        assert_eq!(
            manager.verify_passphrase("wrong passphrase 999"),
            Err(VaultError::WrongPassphrase)
        );
        manager.verify_passphrase(pass1).unwrap();

        // Keychain unlock returns None while PassphraseEveryLaunch is selected.
        assert!(manager.try_unlock_with_keychain().unwrap().is_none());

        // Enable OS keychain auto-unlock.
        let kc_manifest = manager
            .set_unlock_mode(pass1, UnlockMode::OsKeychainAutoUnlock)
            .unwrap();
        assert_eq!(kc_manifest.unlock_mode, UnlockMode::OsKeychainAutoUnlock);
        assert!(kc_manifest.keychain_slot.is_some());
        assert_eq!(keychain.len(), 1);

        let (kc_loaded, kc_cipher) = manager
            .try_unlock_with_keychain()
            .unwrap()
            .expect("keychain unlocks");
        assert_eq!(kc_loaded.unlock_mode, UnlockMode::OsKeychainAutoUnlock);
        assert_eq!(
            kc_cipher.decrypt("memory/db", b"doc-1", &sample).unwrap(),
            b"precious note"
        );

        // Change passphrase; old fails, new unlocks same DEK.
        let pass2 = "second vault passphrase 456";
        manager.change_passphrase(pass1, pass2).unwrap();
        assert!(matches!(
            manager.unlock_with_passphrase(pass1),
            Err(VaultError::WrongPassphrase)
        ));
        let (_, cipher2) = manager.unlock_with_passphrase(pass2).unwrap();
        assert_eq!(
            cipher2.decrypt("memory/db", b"doc-1", &sample).unwrap(),
            b"precious note"
        );

        // Unlock with recovery key & rotate passphrase (also updates keychain slot).
        let pass3 = "recovered vault passphrase 789";
        assert!(matches!(
            manager.unlock_with_recovery_key("AAAA-BBBB-CCCC-DDDD-EEEE-FFFF-2222-3333", pass3),
            Err(VaultError::WrongRecoveryKey)
        ));
        assert!(matches!(
            manager.unlock_with_recovery_key(&recovery1, "short"),
            Err(VaultError::Unavailable(_))
        ));
        let (rec_manifest, cipher3) = manager.unlock_with_recovery_key(&recovery1, pass3).unwrap();
        assert_eq!(
            cipher3.decrypt("memory/db", b"doc-1", &sample).unwrap(),
            b"precious note"
        );
        assert!(matches!(
            manager.unlock_with_passphrase(pass2),
            Err(VaultError::WrongPassphrase)
        ));
        manager.verify_passphrase(pass3).unwrap();
        // Keychain slot still works after recovery rotation.
        assert_eq!(rec_manifest.unlock_mode, UnlockMode::OsKeychainAutoUnlock);
        assert!(manager.try_unlock_with_keychain().unwrap().is_some());

        // Regenerate recovery key: old recovery key must now be rejected, new works.
        let (_, recovery2) = manager.regenerate_recovery_key(pass3).unwrap();
        assert_ne!(recovery1, recovery2);
        assert!(matches!(
            manager.unlock_with_recovery_key(&recovery1, "another passphrase 0000"),
            Err(VaultError::WrongRecoveryKey)
        ));
        let pass4 = "fourth vault passphrase 012";
        let (_, cipher4) = manager.unlock_with_recovery_key(&recovery2, pass4).unwrap();
        assert_eq!(
            cipher4.decrypt("memory/db", b"doc-1", &sample).unwrap(),
            b"precious note"
        );

        // Update auto-lock duration.
        let updated = manager.set_auto_lock(AutoLockDuration::Minutes15).unwrap();
        assert_eq!(updated.auto_lock, AutoLockDuration::Minutes15);

        // Status snapshot reflects manifest and lock state.
        let status = manager.status_from(Some(&updated), true);
        assert!(status.loaded && status.enabled && status.locked);
        assert!(status.has_recovery_key && status.keychain_available);
        assert_eq!(status.auto_lock, AutoLockDuration::Minutes15);

        // Disable OS keychain auto-unlock removes keychain entry.
        let no_kc = manager
            .set_unlock_mode(pass4, UnlockMode::PassphraseEveryLaunch)
            .unwrap();
        assert!(no_kc.keychain_slot.is_none());
        assert_eq!(keychain.len(), 0);
        assert!(manager.try_unlock_with_keychain().unwrap().is_none());

        // Re-enable keychain, then remove vault: both vault.json and keychain entry are cleaned up.
        manager
            .set_unlock_mode(pass4, UnlockMode::OsKeychainAutoUnlock)
            .unwrap();
        assert_eq!(keychain.len(), 1);
        manager.remove_vault().unwrap();
        assert!(!manager.exists());
        assert_eq!(keychain.len(), 0);

        let disabled_status = manager.status_from(None, false);
        assert!(disabled_status.loaded && !disabled_status.enabled && !disabled_status.locked);

        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn keychain_unavailable_refuses_auto_unlock_creation_and_toggle() {
        let dir = temp_dir("no-keychain");
        let manager = VaultManager::new(dir.clone(), None).with_kdf_params(64, 1, 1);
        assert!(!manager.keychain_available());

        let pass = "no keychain passphrase 123";
        assert!(matches!(
            manager.create_vault(
                pass,
                UnlockMode::OsKeychainAutoUnlock,
                AutoLockDuration::Off,
                VaultMigrationState::Active,
            ),
            Err(VaultError::Unavailable(_))
        ));

        manager
            .create_vault(
                pass,
                UnlockMode::PassphraseEveryLaunch,
                AutoLockDuration::Off,
                VaultMigrationState::Active,
            )
            .unwrap();

        assert!(matches!(
            manager.set_unlock_mode(pass, UnlockMode::OsKeychainAutoUnlock),
            Err(VaultError::Unavailable(_))
        ));

        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn profile_scoped_keychain_entry_ids_do_not_collide() {
        let dir_a = temp_dir("slot-primary");
        let dir_b = temp_dir("slot-second");
        let mgr_a = VaultManager::new(dir_a.clone(), None);
        let mgr_b = VaultManager::new(dir_b.clone(), None);
        assert_ne!(mgr_a.keychain_entry_id(), mgr_b.keychain_entry_id());
        assert!(mgr_a.keychain_entry_id().starts_with("local-vault-kek-"));
        assert_eq!(
            mgr_a.keychain_entry_id().len(),
            "local-vault-kek-".len() + 16
        );
        std::fs::remove_dir_all(dir_a).unwrap();
        std::fs::remove_dir_all(dir_b).unwrap();
    }
}
