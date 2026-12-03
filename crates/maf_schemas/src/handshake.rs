//! The server side of the WebSocket handshake, shared by every MAF server implementation.

use std::time::Duration;

use axum::extract::ws::{Message, WebSocket};
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use tokio::time::timeout;
use uuid::Uuid;

use crate::packet::{ServerHandshake, TxPacket};

/// How long the client has to send its first message after the socket is opened.
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(1);

/// Runs the server side of the handshake: the client speaks first, then the server replies with
/// exactly one [`TxPacket::Handshake`] carrying the connection's `id`.
///
/// On success, returns the split halves of the socket, ready for the message loop. If the client
/// sends nothing within [`HANDSHAKE_TIMEOUT`], sends a non-text message, errors or disconnects, the
/// socket is closed and an error is returned.
pub async fn server_handshake(
    ws: WebSocket,
    id: Uuid,
) -> anyhow::Result<(SplitSink<WebSocket, Message>, SplitStream<WebSocket>)> {
    let (mut ws_tx, mut ws_rx) = ws.split();

    // TODO: real error responses/reporting here
    match timeout(HANDSHAKE_TIMEOUT, ws_rx.next()).await {
        Ok(Some(Ok(Message::Text(_message)))) => {
            ws_tx
                .send(Message::Text(
                    serde_json::to_string(&TxPacket::Handshake::<()>(ServerHandshake { id }))?
                        .into(),
                ))
                .await?;

            // TODO: take auth payload and do something
        }
        // Failed to receive a message within the timeout, or an error occurred while receiving
        rest => {
            let mut ws = ws_tx.reunite(ws_rx)?;
            ws.close().await?;

            match rest {
                Ok(Some(Ok(_))) => anyhow::bail!("invalid type received during handshake"),
                Ok(Some(Err(error))) => anyhow::bail!("{error:?}"),
                Ok(None) => anyhow::bail!("websocket closed during handshake"),
                Err(_) => anyhow::bail!("websocket handshake timed out"),
            }
        }
    }

    Ok((ws_tx, ws_rx))
}
