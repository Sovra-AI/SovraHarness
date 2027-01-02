//! Constant-memory replay protection for one authenticated phone connection.

use crate::{development::UiRequest, group::DeviceId};

use super::{ErrorCode, PROTOCOL_VERSION, RemoteOperation, RemoteRequest};

/// Renew the session after this many requests; the runtime supplies a new random
/// nonce on Hello. Old requests cannot become valid again when the counter resets.
pub const MAX_SESSION_REQUESTS: u32 = 4096;

#[derive(Debug)]
pub struct SessionGuard {
    generation: DeviceId,
    session: DeviceId,
    next_sequence: u32,
}

impl SessionGuard {
    pub fn new(generation: DeviceId, session: DeviceId) -> Self {
        Self {
            generation,
            session,
            next_sequence: 1,
        }
    }

    /// Runtime checks the authenticated peer against the live allowlist separately,
    /// before calling this. A consumed sequence is never reused, even on UI error.
    pub fn admit<'a>(&mut self, envelope: &'a RemoteRequest) -> Result<&'a UiRequest, ErrorCode> {
        if envelope.version != PROTOCOL_VERSION {
            return Err(ErrorCode::UnsupportedVersion);
        }
        let RemoteOperation::Control {
            generation,
            session,
            sequence,
            revision,
            request,
        } = &envelope.operation
        else {
            return Err(ErrorCode::InvalidRequest);
        };
        self.take_sequence(*generation, *session, *sequence)?;
        request.validate().map_err(|_| ErrorCode::InvalidRequest)?;
        let mutation = match request {
            // A drag is a tool of the test server on the computer itself.
            UiRequest::Drag { .. } => return Err(ErrorCode::InvalidRequest),
            UiRequest::Inspect {} | UiRequest::Screenshot {} => false,
            UiRequest::AttachPhoto { .. }
            | UiRequest::OpenProjectChat { .. }
            | UiRequest::SendChat { .. }
            | UiRequest::SendCode { .. }
            | UiRequest::Click { .. }
            | UiRequest::Type { .. }
            | UiRequest::Key { .. }
            | UiRequest::Scroll { .. } => true,
        };
        if revision.as_ref().is_some_and(|value| {
            value.len() > 128 || value.is_empty() || value.chars().any(char::is_control)
        }) {
            return Err(ErrorCode::InvalidRequest);
        }
        if mutation && revision.is_none() {
            return Err(ErrorCode::StaleObservation);
        }
        Ok(request)
    }

    /// A record read shares the connection's sequence with its controls, so a replayed
    /// or reordered read is refused the same way; it needs no observed revision.
    pub fn admit_data<'a>(
        &mut self,
        envelope: &'a RemoteRequest,
    ) -> Result<&'a super::DataQuery, ErrorCode> {
        if envelope.version != PROTOCOL_VERSION {
            return Err(ErrorCode::UnsupportedVersion);
        }
        let RemoteOperation::Data {
            generation,
            session,
            sequence,
            query,
        } = &envelope.operation
        else {
            return Err(ErrorCode::InvalidRequest);
        };
        self.take_sequence(*generation, *session, *sequence)?;
        query.validate().map_err(|_| ErrorCode::InvalidRequest)?;
        Ok(query)
    }

    pub fn admit_workspace<'a>(
        &mut self,
        envelope: &'a RemoteRequest,
    ) -> Result<&'a super::WorkspaceOperation, ErrorCode> {
        if envelope.version != PROTOCOL_VERSION {
            return Err(ErrorCode::UnsupportedVersion);
        }
        let RemoteOperation::Workspace {
            generation,
            session,
            sequence,
            request,
        } = &envelope.operation
        else {
            return Err(ErrorCode::InvalidRequest);
        };
        self.take_sequence(*generation, *session, *sequence)?;
        request.validate().map_err(|_| ErrorCode::InvalidRequest)?;
        Ok(request)
    }

    pub fn admit_agent<'a>(
        &mut self,
        envelope: &'a RemoteRequest,
    ) -> Result<&'a super::AgentOperation, ErrorCode> {
        if envelope.version != PROTOCOL_VERSION {
            return Err(ErrorCode::UnsupportedVersion);
        }
        let RemoteOperation::Agent {
            generation,
            session,
            sequence,
            request,
        } = &envelope.operation
        else {
            return Err(ErrorCode::InvalidRequest);
        };
        self.take_sequence(*generation, *session, *sequence)?;
        request.validate().map_err(|_| ErrorCode::InvalidRequest)?;
        Ok(request)
    }

    pub fn admit_workflow<'a>(
        &mut self,
        envelope: &'a RemoteRequest,
    ) -> Result<(&'a super::Press, &'a super::WorkflowOperation), ErrorCode> {
        if envelope.version != PROTOCOL_VERSION {
            return Err(ErrorCode::UnsupportedVersion);
        }
        let RemoteOperation::Workflow {
            generation,
            session,
            sequence,
            press,
            request,
        } = &envelope.operation
        else {
            return Err(ErrorCode::InvalidRequest);
        };
        self.take_sequence(*generation, *session, *sequence)?;
        request.validate().map_err(|_| ErrorCode::InvalidRequest)?;
        Ok((press, request))
    }

    pub fn admit_research<'a>(
        &mut self,
        envelope: &'a RemoteRequest,
    ) -> Result<&'a super::ResearchOperation, ErrorCode> {
        if envelope.version != PROTOCOL_VERSION {
            return Err(ErrorCode::UnsupportedVersion);
        }
        let RemoteOperation::Research {
            generation,
            session,
            sequence,
            request,
        } = &envelope.operation
        else {
            return Err(ErrorCode::InvalidRequest);
        };
        self.take_sequence(*generation, *session, *sequence)?;
        request.validate().map_err(|_| ErrorCode::InvalidRequest)?;
        Ok(request)
    }

    fn take_sequence(
        &mut self,
        generation: DeviceId,
        session: DeviceId,
        sequence: u32,
    ) -> Result<(), ErrorCode> {
        if generation != self.generation
            || session != self.session
            || sequence != self.next_sequence
            || sequence > MAX_SESSION_REQUESTS
        {
            return Err(ErrorCode::StaleSession);
        }
        self.next_sequence += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn control(sequence: u32) -> RemoteRequest {
        RemoteRequest {
            version: 1,
            operation: RemoteOperation::Control {
                generation: DeviceId([1; 32]),
                session: DeviceId([2; 32]),
                sequence,
                revision: None,
                request: UiRequest::Inspect {},
            },
        }
    }

    #[test]
    fn photo_fixture_requires_fresh_observation_and_bounded_content() {
        let raw = include_str!("fixtures/attach-photo-request.json");
        let mut request: RemoteRequest = serde_json::from_str(raw).unwrap();
        let RemoteOperation::Control {
            generation,
            session,
            revision,
            ..
        } = &mut request.operation
        else {
            panic!("control")
        };
        let mut valid = SessionGuard::new(*generation, *session);
        let mut stale = SessionGuard::new(*generation, *session);
        let saved_revision = revision.take();
        assert_eq!(stale.admit(&request), Err(ErrorCode::StaleObservation));
        if let RemoteOperation::Control { revision, .. } = &mut request.operation {
            *revision = saved_revision;
        }
        let photo = valid.admit(&request).unwrap();
        assert!(!format!("{photo:?}").contains("/9j/"));
        let mut oversized = photo.clone();
        if let UiRequest::AttachPhoto { jpeg, .. } = &mut oversized {
            jpeg.0 = "A".repeat(224 * 1024 + 1);
        }
        assert!(oversized.validate().is_err());
    }

    #[test]
    fn chat_and_code_actions_require_observed_revision_and_consume_sequence() {
        for raw in [
            include_str!("fixtures/open-project-chat-request.json"),
            include_str!("fixtures/send-chat-request.json"),
            include_str!("fixtures/send-code-request.json"),
        ] {
            let mut request: RemoteRequest = serde_json::from_str(raw).unwrap();
            let RemoteOperation::Control {
                generation,
                session,
                revision,
                ..
            } = &mut request.operation
            else {
                panic!("control");
            };
            let mut valid = SessionGuard::new(*generation, *session);
            let mut missing_revision = SessionGuard::new(*generation, *session);
            let saved = revision.take();
            assert_eq!(
                missing_revision.admit(&request),
                Err(ErrorCode::StaleObservation)
            );
            assert_eq!(
                missing_revision.admit(&request),
                Err(ErrorCode::StaleSession)
            );
            if let RemoteOperation::Control { revision, .. } = &mut request.operation {
                *revision = saved;
            }
            assert!(valid.admit(&request).is_ok());
            assert_eq!(valid.admit(&request), Err(ErrorCode::StaleSession));
        }
    }

    #[test]
    fn replay_gaps_and_old_connections_are_rejected_without_unbounded_ledger() {
        let mut guard = SessionGuard::new(DeviceId([1; 32]), DeviceId([2; 32]));
        assert_eq!(guard.admit(&control(0)), Err(ErrorCode::StaleSession));
        assert_eq!(guard.admit(&control(2)), Err(ErrorCode::StaleSession));
        assert!(guard.admit(&control(1)).is_ok());
        assert_eq!(guard.admit(&control(1)), Err(ErrorCode::StaleSession));
        for sequence in 2..=MAX_SESSION_REQUESTS {
            assert!(guard.admit(&control(sequence)).is_ok());
        }
        assert_eq!(
            guard.admit(&control(MAX_SESSION_REQUESTS + 1)),
            Err(ErrorCode::StaleSession)
        );
        let mut reconnected = SessionGuard::new(DeviceId([1; 32]), DeviceId([3; 32]));
        assert_eq!(reconnected.admit(&control(1)), Err(ErrorCode::StaleSession));
        let mut restarted = SessionGuard::new(DeviceId([3; 32]), DeviceId([2; 32]));
        assert_eq!(restarted.admit(&control(1)), Err(ErrorCode::StaleSession));
    }

    #[test]
    fn invalid_input_consumes_sequence_and_mutations_require_observation() {
        let mut guard = SessionGuard::new(DeviceId([1; 32]), DeviceId([2; 32]));
        let mut request = control(1);
        if let RemoteOperation::Control { request, .. } = &mut request.operation {
            *request = UiRequest::Type {
                text: "hello".into(),
            };
        }
        assert_eq!(guard.admit(&request), Err(ErrorCode::StaleObservation));
        assert_eq!(guard.admit(&request), Err(ErrorCode::StaleSession));
        if let RemoteOperation::Control {
            sequence, revision, ..
        } = &mut request.operation
        {
            *sequence = 2;
            *revision = Some("observed-revision".into());
        }
        assert!(guard.admit(&request).is_ok());
        if let RemoteOperation::Control {
            sequence, request, ..
        } = &mut request.operation
        {
            *sequence = 3;
            *request = UiRequest::Type { text: "\0".into() };
        }
        assert_eq!(guard.admit(&request), Err(ErrorCode::InvalidRequest));
        request.version = 2;
        assert_eq!(guard.admit(&request), Err(ErrorCode::UnsupportedVersion));
        request.version = 1;
        request.operation = RemoteOperation::Hello {};
        assert_eq!(guard.admit(&request), Err(ErrorCode::InvalidRequest));
    }

    #[test]
    fn workspace_actions_share_replay_protection_with_controls_and_records() {
        let mut guard = SessionGuard::new(DeviceId([1; 32]), DeviceId([2; 32]));
        let workspace = |sequence, id| RemoteRequest {
            version: 1,
            operation: RemoteOperation::Workspace {
                generation: DeviceId([1; 32]),
                session: DeviceId([2; 32]),
                sequence,
                request: super::super::WorkspaceOperation::Inspect { workspace: id },
            },
        };
        assert!(guard.admit_workspace(&workspace(1, 9)).is_ok());
        assert_eq!(
            guard.admit_workspace(&workspace(1, 9)),
            Err(ErrorCode::StaleSession)
        );
        assert!(guard.admit(&control(2)).is_ok());
        assert_eq!(
            guard.admit_workspace(&workspace(3, 0)),
            Err(ErrorCode::InvalidRequest)
        );
        assert_eq!(
            guard.admit_workspace(&workspace(3, 9)),
            Err(ErrorCode::StaleSession)
        );
        let mut other = SessionGuard::new(DeviceId([1; 32]), DeviceId([3; 32]));
        assert_eq!(
            other.admit_workspace(&workspace(1, 9)),
            Err(ErrorCode::StaleSession)
        );
        let data = RemoteRequest {
            version: 1,
            operation: RemoteOperation::Data {
                generation: DeviceId([1; 32]),
                session: DeviceId([2; 32]),
                sequence: 4,
                query: super::super::DataQuery::Skills {},
            },
        };
        assert!(guard.admit_data(&data).is_ok());
        assert!(guard.admit_workspace(&workspace(5, 9)).is_ok());
    }

    #[test]
    fn record_reads_share_the_sequence_with_controls() {
        let mut guard = SessionGuard::new(DeviceId([1; 32]), DeviceId([2; 32]));
        let data = |sequence: u32, query: super::super::DataQuery| RemoteRequest {
            version: 1,
            operation: RemoteOperation::Data {
                generation: DeviceId([1; 32]),
                session: DeviceId([2; 32]),
                sequence,
                query,
            },
        };
        let chats = super::super::DataQuery::Chats { limit: None };
        assert!(guard.admit_data(&data(1, chats.clone())).is_ok());
        assert_eq!(
            guard.admit_data(&data(1, chats.clone())),
            Err(ErrorCode::StaleSession),
            "a read is not replayed either"
        );
        assert!(
            guard.admit(&control(2)).is_ok(),
            "controls continue the same count"
        );
        assert_eq!(
            guard.admit_data(&data(3, super::super::DataQuery::Chats { limit: Some(0) })),
            Err(ErrorCode::InvalidRequest)
        );
        assert_eq!(
            guard.admit_data(&data(3, chats)),
            Err(ErrorCode::StaleSession),
            "an invalid read still consumed its sequence"
        );
        assert_eq!(
            guard.admit_data(&control(4)),
            Err(ErrorCode::InvalidRequest)
        );
    }
}
