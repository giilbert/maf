use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use wasi::clocks::monotonic_clock;

use super::PollableFuture;

/// A future that completes after a duration. Created by [`super::sleep`] and
/// [`super::sleep_until`].
#[must_use = "futures do nothing unless polled"]
#[derive(Debug)]
pub struct SleepFuture {
    inner: PollableFuture,
}

impl Future for SleepFuture {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        self.inner.poll_ready(cx)
    }
}

impl SleepFuture {
    pub fn new(duration: Duration) -> Self {
        // Saturate rather than wrap: a duration longer than ~584 years is "forever" anyway.
        let nanos = u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX);
        let pollable = monotonic_clock::subscribe_duration(nanos);
        Self {
            inner: PollableFuture::new(pollable, Some("sleep")),
        }
    }
}
