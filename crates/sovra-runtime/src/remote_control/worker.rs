//! Each connection has an owned handshake/read/reply loop, cancelled by its actor.
use super::{
    DATA_TIMEOUT, IDLE_TIMEOUT, IO_TIMEOUT, PRE_HELLO_TIMEOUT, UI_TIMEOUT, WORKSPACE_TIMEOUT,
    WorkerMessage, failure, reply_deadline,
};
use async_channel::Sender;
use sovra_core::{
    group::DeviceId,
    remote_control::{ErrorCode, RemoteHandshake, RemoteOperation, RemoteResponse},
};
use std::time::Duration;
use tokio::sync::oneshot;

/// How many "not paired" or "wrong invitation" answers one connection gets
/// before it is closed.
const MAX_REFUSALS: u8 = 3;

pub(super) async fn serve(
    id: u64,
    generation: DeviceId,
    handshake: Box<dyn RemoteHandshake>,
    messages: Sender<WorkerMessage>,
) -> u64 {
    let Ok(Ok(connection)) = tokio::time::timeout(IO_TIMEOUT, handshake.complete()).await else {
        return id;
    };
    if messages
        .send(WorkerMessage::Connected {
            generation,
            id,
            connection: connection.clone(),
        })
        .await
        .is_err()
    {
        connection.close();
        return id;
    }
    let mut refusals = 0_u8;
    let mut established = false;
    loop {
        // Unauthenticated or orphaned multi-relay handshakes expire quickly; once a
        // request succeeds, keep the connection warm through carrier NATs.
        let idle = if established {
            IDLE_TIMEOUT
        } else {
            PRE_HELLO_TIMEOUT
        };
        let Ok(Ok(incoming)) = tokio::time::timeout(idle, connection.receive()).await else {
            break;
        };
        // Give the actor time to report its own outcome, including any folder
        // check before starting an agent. An early timeout can hide an accepted action.
        let grace = Duration::from_secs(2);
        let deadline = match &incoming.request.operation {
            RemoteOperation::Data { .. }
            | RemoteOperation::Agent { .. }
            | RemoteOperation::Workflow { .. }
            | RemoteOperation::Research { .. } => DATA_TIMEOUT + grace,
            RemoteOperation::Workspace { .. } => WORKSPACE_TIMEOUT + grace,
            RemoteOperation::Control { .. } => UI_TIMEOUT + grace,
            RemoteOperation::Pair { .. }
            | RemoteOperation::Hello {}
            | RemoteOperation::Disconnect {} => IO_TIMEOUT,
        };
        let op = match &incoming.request.operation {
            RemoteOperation::Pair { .. } => "pair",
            RemoteOperation::Hello {} => "hello",
            RemoteOperation::Disconnect {} => "disconnect",
            RemoteOperation::Control { .. } => "control",
            RemoteOperation::Data { .. } => "data",
            RemoteOperation::Agent { .. } => "agent",
            RemoteOperation::Workflow { .. } => "workflow",
            RemoteOperation::Research { .. } => "research",
            RemoteOperation::Workspace { .. } => "workspace",
        };
        let started = std::time::Instant::now();
        tracing::debug!(connection = id, op, "phone request received");
        let (reply, received) = oneshot::channel();
        if messages
            .try_send(WorkerMessage::Request {
                generation,
                id,
                peer: connection.peer(),
                request: Box::new(incoming.request),
                reply,
            })
            .is_err()
        {
            break;
        }
        let response = match tokio::time::timeout(deadline, received).await {
            Ok(Ok(response)) => response,
            _ => failure(
                ErrorCode::OutcomeUnknown,
                "Request timed out or access changed. Inspect before retrying.",
            ),
        };
        if matches!(
            &response,
            RemoteResponse::Ready { .. }
                | RemoteResponse::Paired {}
                | RemoteResponse::Result { .. }
        ) {
            established = true;
        }
        // A phone that is not paired, or keeps showing a wrong invitation, is
        // told so a few times and then hung up on: it must not hold one of the
        // few connection places (and the shared request budget) by asking again
        // and again.
        let refused = matches!(
            &response,
            RemoteResponse::Error {
                code: ErrorCode::NotPaired | ErrorCode::InvalidInvitation,
                ..
            }
        );
        if refused {
            refusals += 1;
        }
        // A large reply gets time in proportion to its size, so a window snapshot still
        // reaches a phone on a slow relay instead of timing out and dropping the link.
        // The error's code only: its message can quote what was asked for.
        let error = match &response {
            RemoteResponse::Error { code, .. } => Some(*code),
            RemoteResponse::Paired {}
            | RemoteResponse::Ready { .. }
            | RemoteResponse::Result { .. } => None,
        };
        let handled_ms = started.elapsed().as_millis();
        let sent = matches!(
            tokio::time::timeout(reply_deadline(&response), incoming.reply.send(response)).await,
            Ok(Ok(()))
        );
        let total_ms = started.elapsed().as_millis();
        if sent && error.is_none() {
            tracing::debug!(
                connection = id,
                op,
                handled_ms,
                total_ms,
                "phone request answered"
            );
        } else {
            tracing::info!(
                connection = id,
                op,
                ?error,
                sent,
                handled_ms,
                total_ms,
                "phone request failed"
            );
        }
        if !sent || refusals >= MAX_REFUSALS {
            break;
        }
    }
    tracing::debug!(connection = id, "phone connection ended");
    connection.close();
    id
}
