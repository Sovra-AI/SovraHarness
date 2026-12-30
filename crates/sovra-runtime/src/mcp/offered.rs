//! What each service offered last, kept on this computer.
//!
//! A workflow that uses a service must still read as a sentence on Monday morning,
//! before the service has answered. So the last list of tools stays with the service
//! while it is away, and across a restart. Only a connected service's tools are offered
//! to a chat, and nothing here is asked of a service: a call waits for the connection.
//!
//! It is a file of its own beside the list of services. That list is written at every
//! change of a connection, and the descriptions are far larger and change far less. With
//! local encryption on, it is encrypted as that list is.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use sovra_core::mcp::McpToolInfo;

use super::Actor;

pub(crate) const FILE: &str = "services-offered.json";
const VERSION: u32 = 1;

pub(super) type Offered = BTreeMap<String, Vec<McpToolInfo>>;

#[derive(Default, Serialize, Deserialize)]
struct OfferedFile {
    version: u32,
    /// By the id of the service.
    services: Offered,
}

impl Actor {
    fn offered_path(&self) -> Option<PathBuf> {
        Some(self.catalogue_path.as_ref()?.with_file_name(FILE))
    }

    /// The last list of every service. One that cannot be read is as good as none: each
    /// service gives a new one when it connects.
    pub(super) async fn read_offered(&self) -> Offered {
        let Some(path) = self.offered_path() else {
            return Offered::new();
        };
        let Ok(kept) = tokio::fs::read(&path).await else {
            return Offered::new();
        };
        let bytes = match self.file_vault.decrypt_for(
            crate::vault::DOMAIN_MCP,
            FILE.as_bytes(),
            &kept,
        ) {
            Ok(bytes) => bytes,
            Err(error) => {
                tracing::warn!(%error, "could not decrypt what connected services offered last");
                return Offered::new();
            }
        };
        match serde_json::from_slice::<OfferedFile>(&bytes) {
            Ok(file) if file.version == VERSION => file.services,
            Ok(_) | Err(_) => {
                tracing::warn!("could not read what connected services offered last");
                Offered::new()
            }
        }
    }

    pub(super) async fn save_offered(&self) {
        let Some(path) = self.offered_path() else {
            return;
        };
        // What was not read yet is not written over.
        if self.unread {
            return;
        }
        let file = OfferedFile {
            version: VERSION,
            services: self
                .services
                .iter()
                .filter(|live| !live.service.tools.is_empty())
                .map(|live| (live.service.id.clone(), live.service.tools.clone()))
                .collect(),
        };
        let vault = self.file_vault.clone();
        let written = tokio::task::spawn_blocking(move || {
            let bytes = serde_json::to_vec(&file).map_err(std::io::Error::other)?;
            let bytes = vault
                .encrypt_for(crate::vault::DOMAIN_MCP, FILE.as_bytes(), &bytes)
                .map_err(std::io::Error::other)?;
            crate::terminal::replace_file(&path, &bytes)
        })
        .await
        .unwrap_or_else(|error| Err(std::io::Error::other(error)));
        if let Err(error) = written {
            tracing::warn!(%error, "could not save what connected services offered last");
        }
    }
}
