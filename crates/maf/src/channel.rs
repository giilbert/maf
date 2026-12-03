//! Primitive for sending and receiving messages between the server and the client.

use std::marker::PhantomData;
use std::sync::Arc;

use maf_schemas::packet::{ChannelSendRx, TxPacket};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::sync::broadcast;

use crate::User;
use crate::app::AppState;
use crate::platform::SendError;

/// A named channel that can be used to send and receive messages of type `T` between the server and
/// the client.
///
/// There is no guarantee that messages will be received in the order they were sent and there is no
/// guarantee that messages will be received at all.
///
/// To get a channel, acquire an [`crate::App`] and call [`crate::App::channel`] with the channel's
/// name and the type of data being sent through the channel as a type parameter.
///
/// ## Example
///
/// ```rust
/// App::builder().background(|app: App| async move {
///     let channel = app.channel::<String>("messages");
///     loop {
///         channel.broadcast("Hello, world!".to_string()).await.ok();
///         tasks::sleep(std::time::Duration::from_secs(5)).await;
///     }
/// })
/// ```
///
/// ## Bound Channels
/// A [`Channel`] can be bound to a specific user using [`BoundChannel::new`]. This allows for
/// sending/receiving messages that are specific to that user.
#[derive(Debug)]
pub struct Channel<T> {
    name: String,
    rx: Option<broadcast::Receiver<ChannelSendRx>>,
    state: Arc<AppState>,
    _phantom: PhantomData<T>,
}

#[derive(Debug, thiserror::Error)]
pub enum RecvError {
    #[error("failed to receive message {0}")]
    Recv(#[from] broadcast::error::RecvError),
    #[error("failed to deserialize message")]
    Deserialize(#[from] serde_json::Error),
}

impl<T> Channel<T> {
    pub fn new(state: Arc<AppState>, name: impl ToString) -> Self {
        Self {
            name: name.to_string(),
            state,
            rx: None,
            _phantom: PhantomData,
        }
    }
}

/// Half implementation of channel functionality for sending messages that are serializable.
impl<T: Serialize> Channel<T> {
    /// Sends a message to a single user.
    ///
    /// There is no guarantee that the user will receive the message and messages sent may be
    /// processed out of order.
    pub fn send(&self, user: &User, message: T) -> Result<(), SendError> {
        user.send(TxPacket::ChannelSend {
            channel: &self.name,
            data: &message,
        })?;

        Ok(())
    }

    /// Sends a message to all connected users.
    ///
    /// There is no guarantee that users will receive the message and messages sent may be
    /// processed out of order.
    pub async fn broadcast(&self, message: T) -> Result<(), SendError> {
        let users = self.state.users.read().await;
        for user in users.values() {
            user.send(TxPacket::ChannelSend {
                channel: &self.name,
                data: &message,
            })?;
        }

        Ok(())
    }

    /// Returns the name of the channel.
    pub fn name(&self) -> &str {
        &self.name
    }
}

impl<T: DeserializeOwned> Channel<T> {
    /// Gets the underlying broadcast receiver, creating it based on a strategy if it doesn't exist.
    async fn lazy_get_recv(
        &mut self,
        user: Option<&User>,
    ) -> &mut broadcast::Receiver<ChannelSendRx> {
        if self.rx.is_none() {
            // Look up or create the broadcast channel under a single write lock. Checking with a
            // read lock first and inserting afterwards would let a concurrent caller insert in
            // between, and our insert would then replace its channel and orphan its subscribers.
            let rx = match user {
                // A channel bound to a user gets its own per-user broadcast channel.
                Some(user) => self
                    .state
                    .user_rx_channels
                    .write()
                    .await
                    .entry((user.meta().id, self.name.clone()))
                    .or_default()
                    .tx
                    .subscribe(),
                None => self
                    .state
                    .channels
                    .write()
                    .await
                    .entry(self.name.clone())
                    .or_default()
                    .tx
                    .subscribe(),
            };
            self.rx = Some(rx);
        }

        self.rx.as_mut().expect("rx was just initialized")
    }

    pub async fn recv(&mut self) -> Result<T, RecvError> {
        let message = self.lazy_get_recv(None).await.recv().await?;
        let data = serde_json::from_value(message.data)?;
        Ok(data)
    }

    pub async fn recv_user(&mut self, user: &User) -> Result<T, RecvError> {
        let message = self.lazy_get_recv(Some(user)).await.recv().await?;
        let data = serde_json::from_value(message.data)?;
        Ok(data)
    }
}

/// A channel that is bound to a specific user. [`BoundChannel`] will only send and receive messages
/// that are specific to that user.
pub struct BoundChannel<T> {
    channel: Channel<T>,
    user: User,
}

impl<T> BoundChannel<T> {
    pub fn new(channel: Channel<T>, user: &User) -> Self {
        Self {
            channel,
            user: user.clone(),
        }
    }

    /// Returns a reference to the user this channel is bound to.
    pub fn user(&self) -> &User {
        &self.user
    }

    /// Returns a reference to the underlying channel.
    pub fn channel(&self) -> &Channel<T> {
        &self.channel
    }
}

impl<T: Serialize> BoundChannel<T> {
    /// Sends a message to the user this channel is bound to. For more details, see
    /// [`Channel::send`].
    pub fn send(&self, message: T) -> Result<(), SendError> {
        self.channel.send(&self.user, message)
    }
}

impl<T: DeserializeOwned> BoundChannel<T> {
    /// Receives a message from the user this channel is bound to. For more details, see
    /// [`Channel::recv_user`].
    pub async fn recv(&mut self) -> Result<T, RecvError> {
        self.channel.recv_user(&self.user).await
    }
}

/// Used internally to store broadcast channels in app state without needing to know the type.
#[derive(Debug, Clone)]
pub(crate) struct UntypedChannelBroadcast {
    pub(crate) tx: broadcast::Sender<ChannelSendRx>,
}

const MAX_CHANNEL_BUFFER: usize = 20;

impl Default for UntypedChannelBroadcast {
    fn default() -> Self {
        let (tx, _rx) = broadcast::channel(MAX_CHANNEL_BUFFER);
        Self { tx }
    }
}
