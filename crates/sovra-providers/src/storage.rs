use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sovra_core::models::{
    CatalogSnapshot, ModelConnection, ModelError, ModelPreferences, ModelSecret, ProviderKind,
};
use sovra_core::vault::{SharedVaultCipher, is_encrypted_blob};

const CONNECTIONS_VAULT_DOMAIN: &str = "models/connections";
const CONNECTIONS_VAULT_AAD: &[u8] = b"connections.json";

/// Sync by design: the runtime executes keychain and disk work in `spawn_blocking`.
pub trait CredentialStore: Send + Sync {
    fn get(&self, id: &str) -> Result<ModelSecret, ModelError>;
    fn set(&self, id: &str, secret: &ModelSecret) -> Result<(), ModelError>;
    fn delete(&self, id: &str) -> Result<(), ModelError>;
}

mod split;

const KEYCHAIN_SERVICE: &str = "com.Sovra.SovraHarness.models";

/// The operating system's keychain. A value too long for one entry (Windows
/// Credential Manager allows 1280 characters) is kept across several: see `split`.
#[derive(Debug, Default)]
pub struct OsCredentialStore;

impl split::Entries for OsCredentialStore {
    fn read(&self, id: &str) -> Result<Option<String>, ModelError> {
        let entry = keyring::Entry::new(KEYCHAIN_SERVICE, id).map_err(|_| credential_error())?;
        match entry.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(credential_error()),
        }
    }
    fn write(&self, id: &str, value: &str) -> Result<(), ModelError> {
        keyring::Entry::new(KEYCHAIN_SERVICE, id)
            .map_err(|_| credential_error())?
            .set_password(value)
            .map_err(|_| credential_error())
    }
    fn remove(&self, id: &str) -> Result<(), ModelError> {
        let entry = keyring::Entry::new(KEYCHAIN_SERVICE, id).map_err(|_| credential_error())?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(credential_error()),
        }
    }
}

impl CredentialStore for OsCredentialStore {
    fn get(&self, id: &str) -> Result<ModelSecret, ModelError> {
        split::get(self, id).map(ModelSecret)
    }
    fn set(&self, id: &str, secret: &ModelSecret) -> Result<(), ModelError> {
        split::set(self, id, &secret.0, split::ENTRY_UNITS)
    }
    fn delete(&self, id: &str) -> Result<(), ModelError> {
        split::delete(self, id)
    }
}

/// Dev-only store: keys live in 0600 files so `cargo xtask dev` rebuilds never
/// re-trigger the macOS keychain password prompt (its ACL is bound to the binary's
/// code signature, which changes on every build). Never selected in release builds.
#[derive(Debug)]
pub struct FileCredentialStore {
    directory: PathBuf,
}

impl FileCredentialStore {
    pub fn new(directory: PathBuf) -> Self {
        Self { directory }
    }

    fn path(&self, id: &str) -> Result<PathBuf, ModelError> {
        // Names such as `connection.google` are one file. A dot separates words.
        // It is not a directory, and `..` must not leave this folder.
        let one_file = !id.is_empty()
            && id.chars().all(|character| {
                character.is_ascii_alphanumeric() || character == '-' || character == '.'
            })
            && id.split('.').all(|part| !part.is_empty());
        if !one_file {
            return Err(ModelError("Invalid connection identifier.".into()));
        }
        Ok(self.directory.join(id))
    }
}

impl CredentialStore for FileCredentialStore {
    fn get(&self, id: &str) -> Result<ModelSecret, ModelError> {
        let path = self.path(id)?;
        match std::fs::symlink_metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(ModelSecret::default());
            }
            Err(_) => {
                return Err(ModelError("Could not read the dev credential file.".into()));
            }
            Ok(metadata) => {
                if metadata.file_type().is_symlink() {
                    return Err(ModelError(
                        "Credential files must be real files, not links.".into(),
                    ));
                }
            }
        }
        private_credential_path(&self.directory)?;
        private_credential_file(&path)?;
        match std::fs::read_to_string(path) {
            Ok(secret) => Ok(ModelSecret(secret)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(ModelSecret::default())
            }
            Err(_) => Err(ModelError("Could not read the dev credential file.".into())),
        }
    }
    fn set(&self, id: &str, secret: &ModelSecret) -> Result<(), ModelError> {
        let path = self.path(id)?;
        let write = || -> std::io::Result<()> {
            if std::fs::symlink_metadata(&self.directory)
                .is_ok_and(|metadata| metadata.file_type().is_symlink())
            {
                return Err(std::io::Error::other(
                    "Credential files must live in a real directory, not a link.",
                ));
            }
            std::fs::create_dir_all(&self.directory)?;
            if std::fs::symlink_metadata(&path)
                .is_ok_and(|metadata| metadata.file_type().is_symlink())
            {
                return Err(std::io::Error::other(
                    "Credential files must be real files, not links.",
                ));
            }
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create(true).truncate(false);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt as _;
                use std::os::unix::fs::PermissionsExt as _;
                std::fs::set_permissions(&self.directory, std::fs::Permissions::from_mode(0o700))?;
                options.mode(0o600);
            }
            let mut file = options.open(&path)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                // OpenOptions::mode only applies to new files. Tighten an existing
                // file before replacing its contents too.
                file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
            }
            file.set_len(0)?;
            file.write_all(secret.0.as_bytes())?;
            file.sync_all()?;
            #[cfg(windows)]
            {
                crate::owner_dacl::apply_owner_only_dacl(&self.directory)
                    .map_err(|error| std::io::Error::other(error))?;
                crate::owner_dacl::apply_owner_only_dacl(&path)
                    .map_err(|error| std::io::Error::other(error))?;
            }
            Ok(())
        };
        write().map_err(|_| ModelError("Could not save the dev credential file.".into()))
    }
    fn delete(&self, id: &str) -> Result<(), ModelError> {
        match std::fs::remove_file(self.path(id)?) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err(ModelError(
                "Could not remove the dev credential file.".into(),
            )),
        }
    }
}

fn private_credential_path(path: &Path) -> Result<(), ModelError> {
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|_| ModelError("Could not read the dev credential file.".into()))?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(ModelError(
            "Credential files must live in a real directory, not a link.".into(),
        ));
    }
    owner_only_entry(path, &metadata)
}

fn private_credential_file(path: &Path) -> Result<(), ModelError> {
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|_| ModelError("Could not read the dev credential file.".into()))?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(ModelError(
            "Credential files must be real files, not links.".into(),
        ));
    }
    owner_only_entry(path, &metadata)
}

fn owner_only_entry(path: &Path, metadata: &std::fs::Metadata) -> Result<(), ModelError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = path;
        if metadata.permissions().mode() & 0o077 != 0 {
            return Err(ModelError(
                "Credential files must be accessible only to their owner (directory 0700, files 0600)."
                    .into(),
            ));
        }
    }
    #[cfg(windows)]
    {
        let _ = metadata;
        crate::owner_dacl::require_owner_only_dacl(path).map_err(ModelError)?;
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (path, metadata);
    }
    Ok(())
}

fn credential_error() -> ModelError {
    ModelError("Sovra couldn't open this computer's keychain. Unlock it and try again. Your key was not saved anywhere else.".into())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedModels {
    pub version: u32,
    pub connections: Vec<ModelConnection>,
    pub preferences: ModelPreferences,
}

impl Default for SavedModels {
    fn default() -> Self {
        Self {
            version: 1,
            connections: vec![
                ModelConnection::new("openrouter", ProviderKind::OpenRouter),
                ModelConnection::new("ollama", ProviderKind::Ollama),
            ],
            preferences: ModelPreferences::default(),
        }
    }
}

#[derive(Clone)]
pub struct ModelRepository {
    directory: PathBuf,
    credentials: Arc<dyn CredentialStore>,
    environment_keys: BTreeMap<String, ModelSecret>,
    vault: SharedVaultCipher,
    /// One HTTP client per request time limit, shared by every clone of this
    /// repository, so repeated requests reuse an open connection instead of
    /// paying for a new one (and a new TLS handshake) each time.
    clients: Arc<std::sync::Mutex<BTreeMap<u64, reqwest::Client>>>,
    /// Catalogue files as last read, shared by every clone. Sending text checks
    /// the catalogue before every batch; the check must not parse a file of
    /// thousands of models each time when the file has not changed.
    catalogs: Arc<std::sync::Mutex<BTreeMap<String, ReadCatalog>>>,
}

/// A catalogue file's contents with what identified the file when it was read.
struct ReadCatalog {
    modified: std::time::SystemTime,
    length: u64,
    snapshot: Arc<CatalogSnapshot>,
}

/// Connections are few; past this many remembered catalogues it starts again.
const MAX_READ_CATALOGS: usize = 8;

/// Time limits are a setting, so the cache is bounded: past this many distinct
/// limits it starts again.
const MAX_CACHED_CLIENTS: usize = 8;

impl std::fmt::Debug for ModelRepository {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModelRepository")
            .field("directory", &self.directory)
            .field("vault", &self.vault)
            .finish_non_exhaustive()
    }
}

impl ModelRepository {
    pub fn new(
        directory: PathBuf,
        credentials: Arc<dyn CredentialStore>,
        environment_keys: BTreeMap<String, ModelSecret>,
    ) -> Self {
        Self {
            directory,
            credentials,
            environment_keys,
            vault: SharedVaultCipher::plaintext(),
            clients: Arc::default(),
            catalogs: Arc::default(),
        }
    }

    #[must_use]
    pub fn with_vault(mut self, vault: SharedVaultCipher) -> Self {
        self.vault = vault;
        self
    }

    /// The shared HTTP client for `connection`'s time limit.
    pub(crate) fn http_client(
        &self,
        connection: &ModelConnection,
    ) -> Result<reqwest::Client, ModelError> {
        // A panic while holding the lock leaves a plain map, never a broken invariant.
        let mut clients = self
            .clients
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(client) = clients.get(&connection.timeout_seconds) {
            return Ok(client.clone());
        }
        let client = crate::connection::client(connection)?;
        if clients.len() >= MAX_CACHED_CLIENTS {
            clients.clear();
        }
        clients.insert(connection.timeout_seconds, client.clone());
        Ok(client)
    }

    pub fn load(&self) -> Result<SavedModels, ModelError> {
        // Fail closed when local encryption is locked, even before reading disk.
        self.vault
            .cipher()
            .map_err(|err| ModelError(err.to_string()))?;
        let file = self.directory.join("connections.json");
        match std::fs::read(&file) {
            Ok(raw) => {
                let bytes = self
                    .vault
                    .decrypt_for(CONNECTIONS_VAULT_DOMAIN, CONNECTIONS_VAULT_AAD, &raw)
                    .map_err(|err| ModelError(err.to_string()))?;
                let saved: SavedModels = serde_json::from_slice(&bytes).map_err(|_| {
                    ModelError(
                        "Saved model connections could not be read. The original file has been preserved."
                            .into(),
                    )
                })?;
                if saved.version != 1 {
                    return Err(ModelError(
                        "These model settings were saved by a newer app version.".into(),
                    ));
                }
                Ok(saved)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(SavedModels::default()),
            Err(_) => Err(ModelError("Could not read saved model connections.".into())),
        }
    }

    pub fn save(&self, saved: &SavedModels) -> Result<(), ModelError> {
        let bytes = serde_json::to_vec_pretty(saved)
            .map_err(|_| ModelError("Could not serialize model settings.".into()))?;
        let encoded = self
            .vault
            .encrypt_for(CONNECTIONS_VAULT_DOMAIN, CONNECTIONS_VAULT_AAD, &bytes)
            .map_err(|err| ModelError(err.to_string()))?;
        atomic_bytes(&self.directory.join("connections.json"), &encoded)
    }

    /// Atomically encrypts (`encrypt = true`) or decrypts (`encrypt = false`)
    /// `connections.json` in place when enabling or disabling local encryption.
    pub fn migrate_connections_vault(&self, encrypt: bool) -> Result<(), ModelError> {
        let file = self.directory.join("connections.json");
        let raw = match std::fs::read(&file) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(_) => return Err(ModelError("Could not read saved model connections.".into())),
        };
        if encrypt {
            if is_encrypted_blob(&raw) {
                // Already encrypted: verify it can be decrypted by the active vault key.
                self.vault
                    .decrypt_for(CONNECTIONS_VAULT_DOMAIN, CONNECTIONS_VAULT_AAD, &raw)
                    .map_err(|err| ModelError(err.to_string()))?;
                return Ok(());
            }
            let Some(cipher) = self
                .vault
                .cipher()
                .map_err(|err| ModelError(err.to_string()))?
            else {
                return Err(ModelError(
                    "Local encryption must be unlocked before encrypting model settings.".into(),
                ));
            };
            let encrypted = cipher
                .encrypt(CONNECTIONS_VAULT_DOMAIN, CONNECTIONS_VAULT_AAD, &raw)
                .map_err(|err| ModelError(err.to_string()))?;
            atomic_bytes(&file, &encrypted)
        } else {
            if !is_encrypted_blob(&raw) {
                return Ok(());
            }
            let plaintext = self
                .vault
                .decrypt_for(CONNECTIONS_VAULT_DOMAIN, CONNECTIONS_VAULT_AAD, &raw)
                .map_err(|err| ModelError(err.to_string()))?;
            atomic_bytes(&file, &plaintext)
        }
    }

    pub fn load_ollama_library(
        &self,
    ) -> Result<Option<(Vec<sovra_core::models::OllamaLibraryModel>, u64)>, ModelError> {
        #[derive(Deserialize)]
        struct CachedLibrary {
            models: Vec<sovra_core::models::OllamaLibraryModel>,
            fetched_at: u64,
        }
        let file = self.directory.join("ollama-library.json");
        match std::fs::read(file) {
            Ok(bytes) => Ok(serde_json::from_slice::<CachedLibrary>(&bytes)
                .ok()
                .map(|cached| (cached.models, cached.fetched_at))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(ModelError(
                "Could not read the cached Ollama library.".into(),
            )),
        }
    }

    pub fn save_ollama_library(
        &self,
        models: &[sovra_core::models::OllamaLibraryModel],
        fetched_at: u64,
    ) -> Result<(), ModelError> {
        #[derive(Serialize)]
        struct CachedLibrary<'a> {
            models: &'a [sovra_core::models::OllamaLibraryModel],
            fetched_at: u64,
        }
        atomic_json(
            &self.directory.join("ollama-library.json"),
            &CachedLibrary { models, fetched_at },
        )
    }

    pub fn credential(&self, connection: &ModelConnection) -> Result<ModelSecret, ModelError> {
        if connection.has_credential {
            return self.credentials.get(&connection.id);
        }
        // Environment keys belong to the built-in endpoint, never a user-edited
        // destination bearing the same ID.
        if self.has_environment_key(connection) {
            Ok(self
                .environment_keys
                .get(&connection.id)
                .cloned()
                .unwrap_or_default())
        } else {
            Ok(ModelSecret::default())
        }
    }

    pub fn has_environment_key(&self, connection: &ModelConnection) -> bool {
        matches!(
            (connection.id.as_str(), connection.kind),
            ("openrouter", ProviderKind::OpenRouter) | ("ollama", ProviderKind::Ollama)
        ) && connection.base_url == connection.kind.default_url()
            && self
                .environment_keys
                .get(&connection.id)
                .is_some_and(|k| !k.0.is_empty())
    }

    pub fn set_credential(&self, id: &str, secret: &ModelSecret) -> Result<(), ModelError> {
        self.credentials.set(id, secret)
    }

    /// Reads a secret by its storage id. Empty means nothing is saved.
    pub fn named_secret(&self, id: &str) -> Result<ModelSecret, ModelError> {
        self.credentials.get(id)
    }

    pub fn delete_credential(&self, id: &str) -> Result<(), ModelError> {
        self.credentials.delete(id)
    }

    pub fn load_catalog(&self, id: &str) -> Result<Option<CatalogSnapshot>, ModelError> {
        let file = self.catalog_path(id)?;
        match std::fs::read(file) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes).ok()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(ModelError("Could not read the cached catalog.".into())),
        }
    }

    /// The saved catalogue, parsed again only when the file changed. The file
    /// is still looked at on every call (its time and length), so a catalogue
    /// replaced or removed since the last call is never answered from memory.
    pub(crate) fn catalog_as_saved(
        &self,
        id: &str,
    ) -> Result<Option<Arc<CatalogSnapshot>>, ModelError> {
        let file = self.catalog_path(id)?;
        let unreadable = || ModelError("Could not read the cached catalog.".into());
        let stamp = match std::fs::metadata(&file) {
            Ok(metadata) => metadata.modified().ok().map(|at| (at, metadata.len())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.forget_catalog(id);
                return Ok(None);
            }
            Err(_) => return Err(unreadable()),
        };
        if let Some((modified, length)) = stamp
            && let Some(read) = self.read_catalogs().get(id)
            && read.modified == modified
            && read.length == length
        {
            return Ok(Some(read.snapshot.clone()));
        }
        let Some(snapshot) = self.load_catalog(id)?.map(Arc::new) else {
            self.forget_catalog(id);
            return Ok(None);
        };
        // The stamp was taken before the read: a file replaced in between is
        // remembered under its old stamp and read again next time.
        if let Some((modified, length)) = stamp {
            let mut catalogs = self.read_catalogs();
            if catalogs.len() >= MAX_READ_CATALOGS && !catalogs.contains_key(id) {
                catalogs.clear();
            }
            catalogs.insert(
                id.to_owned(),
                ReadCatalog {
                    modified,
                    length,
                    snapshot: snapshot.clone(),
                },
            );
        }
        Ok(Some(snapshot))
    }

    fn read_catalogs(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, ReadCatalog>> {
        // A panic while holding the lock leaves a plain map, never a broken invariant.
        self.catalogs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn forget_catalog(&self, id: &str) {
        self.read_catalogs().remove(id);
    }

    pub fn save_catalog(&self, id: &str, snapshot: &CatalogSnapshot) -> Result<(), ModelError> {
        let saved = atomic_json(&self.catalog_path(id)?, snapshot);
        // Never trust a file's time alone across this repository's own writes.
        self.forget_catalog(id);
        saved
    }

    pub fn delete_catalog(&self, id: &str) -> Result<(), ModelError> {
        self.forget_catalog(id);
        match std::fs::remove_file(self.catalog_path(id)?) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err(ModelError("Could not remove the cached catalog.".into())),
        }
    }

    fn catalog_path(&self, id: &str) -> Result<PathBuf, ModelError> {
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return Err(ModelError("Invalid connection identifier.".into()));
        }
        Ok(self.directory.join("catalogs").join(format!("{id}.json")))
    }
}

fn atomic_json(path: &Path, value: &impl Serialize) -> Result<(), ModelError> {
    let bytes = serde_json::to_vec_pretty(value)
        .map_err(|_| ModelError("Could not serialize model settings.".into()))?;
    atomic_bytes(path, &bytes)
}

fn atomic_bytes(path: &Path, bytes: &[u8]) -> Result<(), ModelError> {
    let parent = path
        .parent()
        .ok_or_else(|| ModelError("Invalid settings path.".into()))?;
    std::fs::create_dir_all(parent)
        .map_err(|_| ModelError("Could not create model settings directory.".into()))?;
    let temporary = path.with_extension("json.tmp");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let write = || -> std::io::Result<()> {
        let mut file = options.open(&temporary)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        }
        file.write_all(bytes)?;
        file.sync_all()?;
        std::fs::rename(&temporary, path)
    };
    write().map_err(|_| {
        ModelError("Could not save model settings. Existing settings were preserved.".into())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Windows Credential Manager refuses one value this long; it must still save.
    /// CI only type-checks on Windows, so this runs on a Windows developer machine.
    #[cfg(windows)]
    #[test]
    fn a_value_longer_than_one_windows_entry_is_saved_and_read_back() {
        let id = format!("sovra-test-long-value-{}", std::process::id());
        let long = "k".repeat(3000);
        let store = OsCredentialStore;
        store.set(&id, &ModelSecret(long.clone())).unwrap();
        assert_eq!(store.get(&id).unwrap().0, long);
        store.delete(&id).unwrap();
        assert_eq!(store.get(&id).unwrap().0, "");
    }

    #[test]
    fn dev_credentials_roundtrip_without_exposing_values_or_accepting_paths() {
        let path = std::env::temp_dir().join(format!("sovra-dev-key-test-{}", std::process::id()));
        let store = FileCredentialStore::new(path.clone());
        assert_eq!(store.get("openrouter").unwrap().0, "");
        store
            .set("openrouter", &ModelSecret("test-value".into()))
            .unwrap();
        assert_eq!(store.get("openrouter").unwrap().0, "test-value");
        assert!(!format!("{store:?}").contains("test-value"));
        store
            .set(
                "connection.google.client",
                &ModelSecret("client-entry".into()),
            )
            .unwrap();
        store
            .set("connection.google", &ModelSecret("account-entry".into()))
            .unwrap();
        assert_eq!(
            store.get("connection.google.client").unwrap().0,
            "client-entry"
        );
        assert_eq!(store.get("connection.google").unwrap().0, "account-entry");
        assert!(path.join("connection.google.client").is_file());
        assert!(path.join("connection.google").is_file());
        assert!(!path.join("connection").exists());
        store.delete("connection.google").unwrap();
        assert_eq!(store.get("connection.google").unwrap().0, "");
        assert_eq!(
            store.get("connection.google.client").unwrap().0,
            "client-entry"
        );
        for id in [
            "",
            ".",
            "..",
            "../escape",
            "/absolute",
            "other/key",
            "foo..bar",
            "connection.google/../x",
        ] {
            assert!(store.get(id).is_err(), "{id}");
            assert!(store.set(id, &ModelSecret("test-value".into())).is_err());
            assert!(store.delete(id).is_err());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(
                path.join("openrouter"),
                std::fs::Permissions::from_mode(0o644),
            )
            .unwrap();
            store
                .set("openrouter", &ModelSecret("replacement".into()))
                .unwrap();
            assert_eq!(
                std::fs::metadata(path.join("openrouter"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o700
            );
        }
        store.delete("openrouter").unwrap();
        store.delete("openrouter").unwrap();
        store.delete("connection.google.client").unwrap();
        assert_eq!(store.get("openrouter").unwrap().0, "");
        std::fs::remove_dir(path).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn dev_credentials_reject_links_and_group_readable_files() {
        use std::os::unix::fs::{PermissionsExt as _, symlink};

        let path =
            std::env::temp_dir().join(format!("sovra-dev-key-private-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        let store = FileCredentialStore::new(path.clone());
        store
            .set("openrouter", &ModelSecret("test-value".into()))
            .unwrap();
        std::fs::set_permissions(
            path.join("openrouter"),
            std::fs::Permissions::from_mode(0o644),
        )
        .unwrap();
        assert!(store.get("openrouter").is_err());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(store.get("openrouter").is_err());

        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::set_permissions(
            path.join("openrouter"),
            std::fs::Permissions::from_mode(0o600),
        )
        .unwrap();
        std::fs::remove_file(path.join("openrouter")).unwrap();
        symlink(path.join("elsewhere"), path.join("openrouter")).unwrap();
        assert!(store.get("openrouter").is_err());
        assert!(
            store
                .set("openrouter", &ModelSecret("test-value".into()))
                .is_err()
        );
        std::fs::remove_file(path.join("openrouter")).unwrap();
        std::fs::remove_dir(path).unwrap();
    }

    #[test]
    fn preferences_saved_before_appearance_existed_load_as_dark() {
        use sovra_core::models::Appearance;
        let old: ModelPreferences =
            serde_json::from_str(r#"{"favorites":[],"active":null}"#).unwrap();
        assert_eq!(old.appearance, Appearance::Dark);
        let light = ModelPreferences {
            appearance: Appearance::Light,
            ..ModelPreferences::default()
        };
        let round: ModelPreferences =
            serde_json::from_str(&serde_json::to_string(&light).unwrap()).unwrap();
        assert_eq!(round.appearance, Appearance::Light);
    }
    #[derive(Default)]
    struct MemoryCredentials(std::sync::Mutex<BTreeMap<String, ModelSecret>>);
    impl CredentialStore for MemoryCredentials {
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
    #[test]
    fn requests_with_the_same_time_limit_share_one_http_client() {
        let repository = ModelRepository::new(
            std::env::temp_dir(),
            Arc::new(MemoryCredentials::default()),
            BTreeMap::new(),
        );
        let mut connection = ModelConnection::new("ollama", ProviderKind::Ollama);
        let cached = |repository: &ModelRepository| repository.clients.lock().unwrap().len();
        repository.http_client(&connection).unwrap();
        repository.http_client(&connection).unwrap();
        // A clone (the runtime hands clones to its tasks) shares the same clients.
        let handed_to_a_task = repository.clone();
        handed_to_a_task.http_client(&connection).unwrap();
        assert_eq!(cached(&repository), 1);
        connection.timeout_seconds += 1;
        repository.http_client(&connection).unwrap();
        assert_eq!(cached(&repository), 2);
        for extra in 0..20 {
            connection.timeout_seconds += 1 + extra;
            repository.http_client(&connection).unwrap();
        }
        assert!(cached(&repository) <= MAX_CACHED_CLIENTS);
    }

    #[test]
    fn environment_credentials_are_bound_to_protocol_id_and_endpoint() {
        let repo = ModelRepository::new(
            PathBuf::new(),
            Arc::new(MemoryCredentials::default()),
            [(
                "openrouter".into(),
                ModelSecret("environment-secret".into()),
            )]
            .into(),
        );
        let mut connection = ModelConnection::new("openrouter", ProviderKind::OpenRouter);
        assert!(repo.has_environment_key(&connection));
        assert_eq!(
            repo.credential(&connection).unwrap().0,
            "environment-secret"
        );
        connection.base_url = "https://different.example/api/v1".into();
        assert!(!repo.has_environment_key(&connection));
        assert_eq!(repo.credential(&connection).unwrap().0, "");
        let connection = ModelConnection::new("openrouter", ProviderKind::OpenAiCompatible);
        assert!(!repo.has_environment_key(&connection));
        assert_eq!(repo.credential(&connection).unwrap().0, "");
        let connection = ModelConnection::new("custom", ProviderKind::OpenRouter);
        assert!(!repo.has_environment_key(&connection));
    }

    #[test]
    fn settings_and_catalog_roundtrip_without_plaintext_credentials() {
        let path =
            std::env::temp_dir().join(format!("sovra-model-storage-test-{}", std::process::id()));
        let repo = ModelRepository::new(
            path.clone(),
            Arc::new(MemoryCredentials::default()),
            BTreeMap::new(),
        );
        let mut saved = SavedModels::default();
        saved.connections[0].has_credential = true;
        repo.set_credential("openrouter", &ModelSecret("super-secret".into()))
            .unwrap();
        repo.save(&saved).unwrap();
        assert!(
            !std::fs::read_to_string(path.join("connections.json"))
                .unwrap()
                .contains("super-secret")
        );
        assert_eq!(repo.load().unwrap().connections, saved.connections);
        assert_eq!(
            repo.credential(&saved.connections[0]).unwrap().0,
            "super-secret"
        );
        let snapshot = CatalogSnapshot {
            models: vec![],
            fetched_at: 99,
        };
        repo.save_catalog("openrouter", &snapshot).unwrap();
        assert_eq!(repo.load_catalog("openrouter").unwrap(), Some(snapshot));
        assert!(repo.load_catalog("../escape").is_err());
        repo.delete_catalog("openrouter").unwrap();
        repo.delete_credential("openrouter").unwrap();
        assert_eq!(repo.load_catalog("openrouter").unwrap(), None);
        assert_eq!(repo.credential(&saved.connections[0]).unwrap().0, "");
        std::fs::remove_dir_all(path).unwrap();
    }

    /// A catalogue is parsed once while its file stays the same, and a file
    /// changed by anyone (this repository, another copy of it, or by hand) is
    /// read again: permission to send text must follow what is on disk.
    #[test]
    fn a_catalogue_is_parsed_again_only_when_its_file_changed() {
        let path = std::env::temp_dir().join(format!(
            "sovra-model-catalogue-reads-{}",
            std::process::id()
        ));
        let repo = ModelRepository::new(
            path.clone(),
            Arc::new(MemoryCredentials::default()),
            BTreeMap::new(),
        );
        assert!(repo.catalog_as_saved("router").unwrap().is_none());
        let snapshot = |fetched_at| CatalogSnapshot {
            models: vec![],
            fetched_at,
        };
        repo.save_catalog("router", &snapshot(1)).unwrap();
        let first = repo.catalog_as_saved("router").unwrap().unwrap();
        let again = repo.catalog_as_saved("router").unwrap().unwrap();
        assert!(
            Arc::ptr_eq(&first, &again),
            "the unchanged file is not parsed again"
        );

        // Written behind this repository's back, with another length.
        let file = path.join("catalogs").join("router.json");
        std::fs::write(&file, br#"{"models":[],"fetched_at":22222}"#).unwrap();
        assert_eq!(
            repo.catalog_as_saved("router").unwrap().unwrap().fetched_at,
            22222
        );
        // Its own write is never answered from memory, whatever the file's time says.
        repo.save_catalog("router", &snapshot(3)).unwrap();
        assert_eq!(
            repo.catalog_as_saved("router").unwrap().unwrap().fetched_at,
            3
        );
        std::fs::remove_file(&file).unwrap();
        assert!(repo.catalog_as_saved("router").unwrap().is_none());
        assert!(repo.catalog_as_saved("../escape").is_err());
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn connections_json_vault_round_trip_locked_refusal_and_migration() {
        use crate::vault::AesGcmVaultCipher;

        let path =
            std::env::temp_dir().join(format!("sovra-model-vault-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);

        let vault = SharedVaultCipher::plaintext();
        let repo = ModelRepository::new(
            path.clone(),
            Arc::new(MemoryCredentials::default()),
            BTreeMap::new(),
        )
        .with_vault(vault.clone());

        // Start in plaintext mode: connections.json is written as readable JSON.
        let mut saved = SavedModels::default();
        saved.connections[0].name = "Private Router".into();
        repo.save(&saved).unwrap();
        let conn_path = path.join("connections.json");
        let plain_bytes = std::fs::read(&conn_path).unwrap();
        assert!(!is_encrypted_blob(&plain_bytes));
        assert!(String::from_utf8_lossy(&plain_bytes).contains("Private Router"));

        // Attempting to encrypt while vault is still plaintext fails cleanly.
        assert!(repo.migrate_connections_vault(true).is_err());

        // Unlock vault and migrate plaintext -> encrypted.
        let cipher: Arc<dyn sovra_core::vault::VaultCipher> =
            Arc::new(AesGcmVaultCipher::new([0x55; 32]));
        vault.unlock(cipher.clone());
        repo.migrate_connections_vault(true).unwrap();

        let enc_bytes = std::fs::read(&conn_path).unwrap();
        assert!(is_encrypted_blob(&enc_bytes));
        assert!(!enc_bytes.windows(14).any(|w| w == b"Private Router"));

        // Idempotent re-encryption succeeds.
        repo.migrate_connections_vault(true).unwrap();
        assert_eq!(repo.load().unwrap().connections, saved.connections);

        // Save directly while unlocked writes encrypted SVE1 bytes.
        saved.connections[0].name = "Updated Encrypted Router".into();
        repo.save(&saved).unwrap();
        let enc_bytes_2 = std::fs::read(&conn_path).unwrap();
        assert!(is_encrypted_blob(&enc_bytes_2));
        assert!(
            !enc_bytes_2
                .windows(24)
                .any(|w| w == b"Updated Encrypted Router")
        );
        assert_eq!(repo.load().unwrap().connections, saved.connections);

        // Locking the vault refuses both load and save without touching disk.
        vault.lock();
        assert!(repo.load().is_err());
        assert!(repo.save(&saved).is_err());
        assert!(repo.migrate_connections_vault(false).is_err());
        assert_eq!(std::fs::read(&conn_path).unwrap(), enc_bytes_2);

        // Unlock and migrate encrypted -> plaintext.
        vault.unlock(cipher);
        repo.migrate_connections_vault(false).unwrap();
        let back_to_plain = std::fs::read(&conn_path).unwrap();
        assert!(!is_encrypted_blob(&back_to_plain));
        assert!(String::from_utf8_lossy(&back_to_plain).contains("Updated Encrypted Router"));
        // Idempotent plaintext migration succeeds.
        repo.migrate_connections_vault(false).unwrap();

        vault.set_plaintext();
        assert_eq!(repo.load().unwrap().connections, saved.connections);

        std::fs::remove_dir_all(path).unwrap();
    }
}
