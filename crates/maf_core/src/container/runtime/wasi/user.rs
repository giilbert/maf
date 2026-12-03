use tokio::sync::mpsc;
use wasmtime::component::Resource;
use wasmtime_wasi::async_trait;
use wasmtime_wasi_io::poll;

use super::bindings;
use super::errors::ListenError;
use crate::container::ContainerData;
use crate::interface::BoxedConnection;

pub struct UserImpl {
    pub connection: BoxedConnection,
}

pub struct FutureUserImpl {
    next_user: Option<BoxedConnection>,
    channel: mpsc::Receiver<BoxedConnection>,
    /// Set once the channel is closed and drained.
    closed: bool,
}

impl FutureUserImpl {
    pub fn new(container_data: &mut ContainerData) -> Result<Self, bindings::ListenError> {
        Ok(Self {
            next_user: None,
            closed: false,
            channel: container_data
                .connection_rx
                .take()
                .ok_or(bindings::ListenError::AlreadyListening)?,
        })
    }
}

impl bindings::HostFutureUser for ContainerData {
    async fn drop(&mut self, user: Resource<FutureUserImpl>) -> anyhow::Result<()> {
        let mut future_user = self.resources.delete(user)?;
        future_user.channel.close();
        Ok(())
    }

    async fn get(
        &mut self,
        future_user: Resource<FutureUserImpl>,
    ) -> Result<Resource<UserImpl>, ListenError> {
        let future_user = self.resources.get_mut(&future_user)?;
        match future_user.next_user.take() {
            Some(handle) => {
                self.update_last_activity();
                Ok(self.resources.push(UserImpl { connection: handle })?)
            }
            // Without this, a guest polling a closed channel would get `NotReady` forever.
            None if future_user.closed => Err(bindings::ListenError::Closed.into()),
            None => Err(bindings::ListenError::NotReady.into()),
        }
    }

    async fn subscribe(
        &mut self,
        future_user: Resource<FutureUserImpl>,
    ) -> Result<Resource<bindings::Pollable>, ListenError> {
        Ok(poll::subscribe(&mut self.resources, future_user)?)
    }
}

#[async_trait]
impl wasmtime_wasi::p2::Pollable for FutureUserImpl {
    async fn ready(&mut self) {
        // Ready if a user is buffered or the channel is done. Never receive again while a user is
        // buffered: that would overwrite (and drop) it.
        if self.next_user.is_some() || self.closed {
            return;
        }
        match self.channel.recv().await {
            Some(user) => self.next_user = Some(user),
            None => self.closed = true,
        }
    }
}

pub struct FutureMessageImpl {
    next_message: Option<bindings::Message>,
    channel: mpsc::Receiver<bindings::Message>,
    /// Set once the channel is closed *and* drained. (`Receiver::is_closed` is true as soon as the
    /// senders are gone, even while messages are still buffered.)
    closed: bool,
}

#[async_trait]
impl wasmtime_wasi::p2::Pollable for FutureMessageImpl {
    async fn ready(&mut self) {
        if self.next_message.is_some() || self.closed {
            return;
        }
        match self.channel.recv().await {
            Some(message) => self.next_message = Some(message),
            None => self.closed = true,
        }
    }
}

impl bindings::HostFutureMessage for ContainerData {
    async fn drop(&mut self, future_message: Resource<FutureMessageImpl>) -> anyhow::Result<()> {
        let mut future_message = self.resources.delete(future_message)?;
        future_message.channel.close();
        Ok(())
    }

    async fn get(
        &mut self,
        future_message: Resource<FutureMessageImpl>,
    ) -> Result<bindings::Message, ListenError> {
        let future_message = self.resources.get_mut(&future_message)?;

        // Hand out buffered messages before reporting the channel as closed, so the last messages
        // sent before a disconnect are not lost.
        match future_message.next_message.take() {
            Some(handle) => {
                self.update_last_activity();
                Ok(handle)
            }
            None if future_message.closed => Err(bindings::ListenError::Closed.into()),
            None => Err(bindings::ListenError::NotReady.into()),
        }
    }

    async fn subscribe(
        &mut self,
        future_message: Resource<FutureMessageImpl>,
    ) -> Result<Resource<bindings::Pollable>, ListenError> {
        Ok(poll::subscribe(&mut self.resources, future_message)?)
    }
}

impl bindings::HostUser for ContainerData {
    async fn drop(&mut self, user: Resource<UserImpl>) -> anyhow::Result<()> {
        tracing::trace!("drop(user {})", user.rep());
        Ok(())
    }

    async fn meta(&mut self, user: Resource<UserImpl>) -> anyhow::Result<bindings::UserMeta> {
        let user = self.resources.get_mut(&user)?;
        Ok(bindings::UserMeta {
            id: user.connection.id().as_u64_pair(),
            auth: match user.connection.auth() {
                Some(auth) => Some(
                    serde_json::to_string(auth)
                        .map_err(|e| anyhow::anyhow!("failed to serialize auth data: {}", e))?,
                ),
                None => None,
            },
        })
    }

    async fn listen_message(
        &mut self,
        user: Resource<bindings::User>,
    ) -> anyhow::Result<Resource<bindings::FutureMessage>, ListenError> {
        let message_rx = self
            .resources
            .get(&user)?
            .connection
            .get_message_channel()
            .await?;

        Ok(self.resources.push(FutureMessageImpl {
            channel: message_rx,
            next_message: None,
            closed: false,
        })?)
    }

    async fn send(
        &mut self,
        user: Resource<bindings::User>,
        message: bindings::Message,
    ) -> anyhow::Result<Result<(), bindings::SendError>> {
        let user = self.resources.get_mut(&user)?;

        Ok(user.connection.send(message))
    }

    async fn disconnect(
        &mut self,
        resource: Resource<bindings::User>,
    ) -> anyhow::Result<Result<(), bindings::SendError>> {
        let user = self.resources.get_mut(&resource)?;
        Ok(user.connection.disconnect())
    }
}
