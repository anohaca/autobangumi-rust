use std::io::{self, Write};

use axum::body::Body;
use axum::http::header::CONTENT_TYPE;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use futures_util::stream;
use tokio::sync::mpsc;

const JSON_CHUNK_SIZE: usize = 64 * 1024;

pub(crate) struct JsonChunkWriter {
    sender: mpsc::Sender<Result<Bytes, io::Error>>,
    buffer: Vec<u8>,
}

impl JsonChunkWriter {
    fn new(sender: mpsc::Sender<Result<Bytes, io::Error>>) -> Self {
        Self {
            sender,
            buffer: Vec::with_capacity(JSON_CHUNK_SIZE),
        }
    }

    fn flush_chunk(&mut self) -> io::Result<()> {
        if self.buffer.is_empty() {
            return Ok(());
        }

        let mut chunk = Vec::with_capacity(JSON_CHUNK_SIZE);
        std::mem::swap(&mut chunk, &mut self.buffer);
        self.sender
            .blocking_send(Ok(Bytes::from(chunk)))
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "JSON response closed"))
    }
}

impl Drop for JsonChunkWriter {
    fn drop(&mut self) {
        let _ = self.flush_chunk();
    }
}

impl Write for JsonChunkWriter {
    fn write(&mut self, mut data: &[u8]) -> io::Result<usize> {
        let written = data.len();

        while !data.is_empty() {
            let remaining = JSON_CHUNK_SIZE - self.buffer.len();
            let size = remaining.min(data.len());
            self.buffer.extend_from_slice(&data[..size]);
            data = &data[size..];

            if self.buffer.len() == JSON_CHUNK_SIZE {
                self.flush_chunk()?;
            }
        }

        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.flush_chunk()
    }
}

pub(crate) fn streaming_json_response<F>(producer: F) -> Response
where
    F: FnOnce(JsonChunkWriter) -> io::Result<()> + Send + 'static,
{
    let (sender, receiver) = mpsc::channel(8);
    tokio::task::spawn_blocking(move || {
        let writer = JsonChunkWriter::new(sender);
        if let Err(error) = producer(writer) {
            log::error!("JSON streaming response failed: {error}");
        }
    });

    let body_stream = stream::unfold(receiver, |mut receiver| async move {
        receiver.recv().await.map(|chunk| (chunk, receiver))
    });

    Response::builder()
        .header(CONTENT_TYPE, "application/json")
        .body(Body::from_stream(body_stream))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}
