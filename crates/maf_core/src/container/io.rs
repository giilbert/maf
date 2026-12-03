use std::pin::Pin;
use std::task::Poll;

use async_trait::async_trait;
use bytes::Bytes;
use tokio::io::AsyncWrite;
use tokio::sync::mpsc;
use wasmtime_wasi::cli::{IsTerminal, StdoutStream};

/// A factory for creating [`ContainerStdout`]. This is needed because WASI uses factory-pattern
/// for creating custom stdout streams.
#[derive(Debug, Clone)]
pub struct ContainerStdoutFactory {
    output_tx: mpsc::Sender<String>,
}

impl ContainerStdoutFactory {
    pub fn new(output_tx: mpsc::Sender<String>) -> Self {
        Self { output_tx }
    }
}

impl IsTerminal for ContainerStdoutFactory {
    fn is_terminal(&self) -> bool {
        false
    }
}

impl StdoutStream for ContainerStdoutFactory {
    fn async_stream(&self) -> Box<dyn AsyncWrite + Send + Sync> {
        Box::new(ContainerStdout {
            buffer_length: 0,
            buffer: Vec::new(),
            line_buffer: String::new(),
            output_tx: self.output_tx.clone(),
        })
    }
}

/// A custom stdout stream that conveniently buffers user-generated output and sends it to the
/// provided channel line-by-line.
pub struct ContainerStdout {
    /// Buffered output chunks. Does not output anything until `.flush()` is called.
    buffer: Vec<Bytes>,
    buffer_length: usize,
    /// Used to store incomplete lines between flushes.
    line_buffer: String,
    /// Channel to send output lines to.
    pub(super) output_tx: mpsc::Sender<String>,
}

/// Upper bound on guest output held in host memory (pending chunks plus an unterminated line).
///
/// Guest memory is capped by the resource limiter, but these buffers live on the host, so they need
/// their own limit. Past it, pending output is flushed early and an over-long line is emitted as is.
const MAX_BUFFERED_OUTPUT: usize = 64 * 1024;

impl ContainerStdout {
    /// Moves pending chunks into the line buffer and sends every complete line to the output
    /// channel. If the remaining partial line exceeds [`MAX_BUFFERED_OUTPUT`], it is sent as well.
    fn process_buffer(&mut self) -> std::io::Result<()> {
        let buffer = self.buffer.concat();
        self.buffer.clear();
        self.buffer_length = 0;

        self.line_buffer += &String::from_utf8_lossy(&buffer);

        while let Some(pos) = self.line_buffer.find('\n') {
            let line = self.line_buffer.drain(..=pos).collect::<String>();
            self.send_line(line)?;
        }

        if self.line_buffer.len() > MAX_BUFFERED_OUTPUT {
            let line = std::mem::take(&mut self.line_buffer);
            self.send_line(line)?;
        }

        Ok(())
    }

    fn send_line(&self, line: String) -> std::io::Result<()> {
        self.output_tx.try_send(line).map_err(|_| {
            std::io::Error::new(std::io::ErrorKind::BrokenPipe, "failed to send output")
        })
    }
}

impl AsyncWrite for ContainerStdout {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        self.buffer_length += buf.len();
        self.buffer.push(Bytes::copy_from_slice(buf));

        // Without this, a guest that never flushes could grow `buffer` without bound.
        if self.buffer_length > MAX_BUFFERED_OUTPUT {
            self.process_buffer()?;
        }

        Poll::Ready(Ok(buf.len()))
    }

    fn poll_flush(
        mut self: Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
    ) -> Poll<std::io::Result<()>> {
        Poll::Ready(self.process_buffer())
    }

    fn poll_shutdown(
        self: Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
    ) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

#[async_trait]
impl wasmtime_wasi::p2::Pollable for ContainerStdout {
    async fn ready(&mut self) {}
}
