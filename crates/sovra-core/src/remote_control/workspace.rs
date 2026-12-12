//! Phone workspace requests carry only a package identity or an owned session.
//! Publisher messages never select another plugin's tools, storage or permissions.

use serde::{Deserialize, Serialize};

use crate::plugins::{WorkspaceRequest, valid_plugin_id};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum WorkspaceOperation {
    Open {
        plugin_id: String,
    },
    Inspect {
        workspace: u64,
    },
    Message {
        workspace: u64,
        revision: String,
        message: String,
    },
    Close {
        workspace: u64,
    },
}

impl WorkspaceOperation {
    pub fn validate(&self) -> Result<(), super::WireError> {
        match self {
            Self::Open { plugin_id } => {
                if !valid_plugin_id(plugin_id) {
                    return Err(super::WireError);
                }
            }
            Self::Inspect { workspace } | Self::Close { workspace } => {
                if *workspace == 0 {
                    return Err(super::WireError);
                }
            }
            Self::Message {
                workspace,
                revision,
                message,
            } => {
                if *workspace == 0
                    || revision.is_empty()
                    || revision.len() > 128
                    || !revision
                        .bytes()
                        .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
                    || WorkspaceRequest::parse(message.as_bytes()).is_err()
                {
                    return Err(super::WireError);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_missing_observation_cross_plugin_payloads_and_invalid_sessions() {
        assert!(
            WorkspaceOperation::Open {
                plugin_id: "../../other".into()
            }
            .validate()
            .is_err()
        );
        assert!(
            WorkspaceOperation::Inspect { workspace: 0 }
                .validate()
                .is_err()
        );
        let message = r#"{"version":1,"request_id":1,"action":{"type":"read_state"}}"#;
        let mut operation = WorkspaceOperation::Message {
            workspace: 1,
            revision: "1-a".into(),
            message: message.into(),
        };
        assert!(operation.validate().is_ok());
        if let WorkspaceOperation::Message { revision, .. } = &mut operation {
            revision.clear();
        }
        assert!(operation.validate().is_err());
        assert!(
            serde_json::from_str::<WorkspaceOperation>(
                r#"{"action":"open","plugin_id":"org.example.chart","shell":"bad"}"#
            )
            .is_err()
        );
    }
}
