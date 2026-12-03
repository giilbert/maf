mod gen_vec;
mod runtime;
mod task;
pub mod timers;
mod waker;

use std::future::{Future, IntoFuture};
use std::pin::Pin;
use std::rc::Rc;
use std::task::Poll;

pub use futures_util;
use runtime::JoinHandle;
pub use runtime::Runtime;
use timers::SleepFuture;
use wasi::io::poll::Pollable;

/// Spawns a new asynchronous task on the current runtime.
pub fn spawn<T: IntoFuture + 'static>(fut: T) -> JoinHandle<T::Output> {
    Runtime::current().spawn(fut)
}

/// Sleeps until the specified instant.
pub fn sleep_until(instant: std::time::Instant) -> SleepFuture {
    let duration = instant
        .checked_duration_since(std::time::Instant::now())
        .unwrap_or_default();
    SleepFuture::new(duration)
}

/// Sleeps for the specified duration.
pub fn sleep(duration: std::time::Duration) -> SleepFuture {
    SleepFuture::new(duration)
}

/// Polls a WASI [`Pollable`] as a future.
///
/// The pollable stays owned by this future: it is re-checked on every poll, so a spurious wake-up
/// (for example another `select!` branch waking the task) cannot make it resolve early. The runtime
/// only keeps a weak reference to it, so dropping the future also unregisters it.
#[derive(Debug)]
pub(crate) struct PollableFuture {
    pollable: Rc<Pollable>,
    name: Option<&'static str>,
}

impl PollableFuture {
    pub(crate) fn new(pollable: Pollable, name: Option<&'static str>) -> Self {
        Self {
            pollable: Rc::new(pollable),
            name,
        }
    }

    pub(crate) fn poll_ready(&self, cx: &std::task::Context<'_>) -> Poll<()> {
        if self.pollable.ready() {
            Poll::Ready(())
        } else {
            Runtime::new_waker(cx, &self.pollable, self.name);
            Poll::Pending
        }
    }
}

#[must_use = "futures do nothing unless polled"]
#[derive(Debug)]
pub struct WaitForPollable {
    inner: PollableFuture,
}

impl WaitForPollable {
    /// Optionally sets a name for the pollable being waited on, which can be used for debugging
    /// purposes.
    pub fn named(mut self, name: &'static str) -> Self {
        self.inner.name = Some(name);
        self
    }
}

/// Waits for a [`Pollable`] to become ready. Useful for waiting on WASI I/O operations where
/// getting a result from I/O is handled by a separate method.
pub fn wait_for(pollable: Pollable) -> WaitForPollable {
    WaitForPollable {
        inner: PollableFuture::new(pollable, None),
    }
}

impl Future for WaitForPollable {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> Poll<Self::Output> {
        self.inner.poll_ready(cx)
    }
}
