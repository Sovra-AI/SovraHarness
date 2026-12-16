//! Each connection has an owned handshake/read/reply loop, cancelled by its actor.
use super::{IDLE_TIMEOUT, IO_TIMEOUT, WorkerMessage, failure, reply_deadline};
use async_channel::Sender;
use sovra_core::{
    group::DeviceId,
    remote_control::{ErrorCode, RemoteHandshake, RemoteResponse},
};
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
    loop {
        // A phone that pauses between requests (a glance at another app, a lift, a
        // tunnel) keeps its place: the transport's keep-alives hold the path open and
        // the next request needs no new handshake through a relay.
        let Ok(Ok(incoming)) = tokio::time::timeout(IDLE_TIMEOUT, connection.receive()).await
        else {
            break;
        };
        let deadline = if matches!(
            incoming.request.operation,
            sovra_core::remote_control::RemoteOperation::Workspace { .. }
        ) {
            std::time::Duration::from_secs(67)
        } else {
            IO_TIMEOUT
        };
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
        let bytes = serde_json::to_vec(&response).map_or(0, |bytes| bytes.len());
        if !matches!(
            tokio::time::timeout(reply_deadline(bytes), incoming.reply.send(response)).await,
            Ok(Ok(()))
        ) || refusals >= MAX_REFUSALS
        {
            break;
        }
    }
    connection.close();
    id
}
