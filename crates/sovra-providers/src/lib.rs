//! IO adapters for model catalogs, configurable providers, secure credentials and
//! online storage (S3-language buckets, `WebDAV` folders, Azure Blob containers).
//! The composition root registers providers; runtime owns their tasks and lifecycle.

mod auth;
mod catalog;
mod connection;
mod destination;
mod embeddings;
mod ollama_library;
mod online_storage;
mod outlets;
pub mod server;
mod sigv4;
mod summaries;
mod transport;
pub mod vault;
pub use destination::ResolvedModel;
mod owner_dacl;
mod storage;
pub use embeddings::HttpEmbedder;
pub use ollama_library::{
    fetch_ollama_library, fetch_ollama_library_from, parse_ollama_library_html,
};
pub use online_storage::HttpStorage;
pub use outlets::HttpModelOutlets;
pub use summaries::HttpSummarizer;

pub use auth::{
    AuthError, GoogleAuthFlow, GoogleIdentity, GoogleOAuthConfig, SignInProof, hash_password,
    verify_password,
};
pub use catalog::{
    AnthropicProvider, CompatibleProvider, OllamaProvider, OpenRouterProvider, pull_ollama,
    test_connection, verify_key,
};
pub use connection::{endpoint, model_turn_timeout, ollama_bind_address, validate_connection};
#[cfg(windows)]
pub use owner_dacl::{apply_owner_only_dacl, require_owner_only_dacl};
pub use storage::{
    CredentialStore, FileCredentialStore, ModelRepository, OsCredentialStore, SavedModels,
};
