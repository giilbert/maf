use std::sync::atomic::AtomicBool;
use std::time::Duration;

use anyhow::Context;
use axum::extract::ws::{Message, WebSocket};
use futures_util::{SinkExt, StreamExt};
use maf::platform::Message as PlatformMessage;
use maf::prelude::Uuid;
use maf_schemas::packet::{ServerHandshake, TxPacket};
use tokio::sync::{Mutex, mpsc};
use tokio::time::timeout;

pub struct Connection {
    pub(crate) platform: maf::platform::RawUser,
}

impl Connection {
    pub async fn new(ws: WebSocket, auth_data: Option<serde_json::Value>) -> anyhow::Result<Self> {
        let id = Uuid::new_v4();
        let (mut ws_tx, mut ws_rx) = ws.split();

        // The client speaks first; reply with exactly one handshake (as `maf_core` does).
        // TODO: Refactor this duplicated code (in maf_platform_host/../container.rs)
        match timeout(Duration::from_secs(1), ws_rx.next()).await {
            Ok(Some(Ok(Message::Text(_message)))) => {
                ws_tx
                    .send(Message::Text(
                        serde_json::to_string(&TxPacket::Handshake::<()>(ServerHandshake { id }))?
                            .into(),
                    ))
                    .await?;

                // TODO: take auth payload and do something
            }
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

        let (server_send_tx, mut server_send_rx) = mpsc::channel::<PlatformMessage>(100);
        let (client_send_tx, client_send_rx) = mpsc::channel::<PlatformMessage>(100);

        tokio::spawn(async move {
            let run = move || async move {
                loop {
                    tokio::select! {
                        msg = ws_rx.next() => {
                            let msg = match msg {
                                Some(Ok(msg)) => msg,
                                Some(Err(err)) => anyhow::bail!("websocket receive error: {err}"),
                                // Client went away. Returning drops `client_send_tx`, which is how
                                // the app learns the user disconnected.
                                None => break,
                            };

                            match msg {
                                Message::Text(..) | Message::Binary(..) => {
                                    forward_to_app(&client_send_tx, platform_message_from_ws(msg))
                                        .await?;
                                }
                                Message::Close(_) => break,
                                // Pings are answered by axum; pongs need no handling.
                                Message::Ping(_) | Message::Pong(_) => {}
                            }
                        }
                        packet = server_send_rx.recv() => {
                            let Some(packet) = packet else {
                                // The app dropped the user: close the socket.
                                ws_tx.close().await.ok();
                                break;
                            };
                            ws_tx
                                .send(ws_message_from_platform(packet))
                                .await
                                .context("failed to send message to websocket")?;
                        }
                    }
                }

                Ok(())
            };

            if let Err(err) = run().await {
                tracing::warn!(error = ?err, "websocket connection error");
            }
        });

        Ok(Self {
            platform: maf::platform::RawUser {
                messages_tx: server_send_tx,
                messages_rx: Mutex::new(client_send_rx),
                meta: maf::user::UserMeta {
                    id,
                    auth: auth_data,
                },
                is_disconnected: AtomicBool::new(false),
            },
        })
    }
}

/// How long an incoming message may wait for room in the app's queue before the client is treated
/// as too fast (or the app as stuck) and disconnected.
const FORWARD_TIMEOUT: Duration = Duration::from_secs(5);

/// Forwards a client message to the app, applying backpressure instead of disconnecting the client
/// the moment the queue is full.
async fn forward_to_app(
    client_send_tx: &mpsc::Sender<PlatformMessage>,
    message: PlatformMessage,
) -> anyhow::Result<()> {
    timeout(FORWARD_TIMEOUT, client_send_tx.send(message))
        .await
        .context("app did not accept message in time")?
        .context("app stopped receiving messages")
}

/// Converts an axum WebSocket Message into a maf PlatformMessage, failing if the axum message is an
/// unsupported type (e.g. not text or binary messages). The caller must ensure that only text and
/// binary messages are passed to this function, without everything else being handled elsewhere.
fn platform_message_from_ws(msg: Message) -> PlatformMessage {
    match msg {
        Message::Text(text) => PlatformMessage::Text(text.to_string()),
        Message::Binary(bin) => PlatformMessage::Binary(bin.to_vec()),
        _ => unreachable!("only text and binary messages are handled"),
    }
}

/// Converts a maf PlatformMessage into an axum WebSocket Message.
fn ws_message_from_platform(msg: PlatformMessage) -> Message {
    match msg {
        PlatformMessage::Text(text) => Message::Text(text.into()),
        PlatformMessage::Binary(bin) => Message::Binary(bin.into()),
    }
}
