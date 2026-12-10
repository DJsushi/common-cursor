//! Async client helper: connect to the daemon's socket, send requests, read events.

use std::io;
use std::path::{Path, PathBuf};

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};

use crate::{Event, Request, RequestBody, Response, ResponseBody};

/// The daemon socket: `$XDG_RUNTIME_DIR/common-cursor.sock` (the temp dir if unset).
#[must_use]
pub fn default_socket_path() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map_or_else(std::env::temp_dir, PathBuf::from)
        .join("common-cursor.sock")
}

/// One connection to the daemon.
#[derive(Debug)]
pub struct Client {
    /// Lines from the daemon.
    reader: BufReader<OwnedReadHalf>,
    /// Lines to the daemon.
    writer: OwnedWriteHalf,
    /// Id of the next request.
    next_id: u64,
}

impl Client {
    /// Connect to the daemon socket at `path`.
    ///
    /// # Errors
    /// The daemon is not running or the socket is not accessible.
    pub async fn connect(path: &Path) -> io::Result<Self> {
        let (r, writer) = UnixStream::connect(path).await?.into_split();
        Ok(Self {
            reader: BufReader::new(r),
            writer,
            next_id: 1,
        })
    }

    /// Send a request and wait for its response.
    ///
    /// # Errors
    /// Connection errors or malformed responses.
    pub async fn request(&mut self, body: RequestBody) -> io::Result<ResponseBody> {
        let id = self.next_id;
        self.next_id += 1;
        let mut line = serde_json::to_string(&Request { id, body })?;
        line.push('\n');
        self.writer.write_all(line.as_bytes()).await?;
        loop {
            let resp: Response = self.read_line().await?.ok_or_else(closed)?;
            if resp.id == id {
                return Ok(resp.result);
            }
        }
    }

    /// Turn this connection into an event stream; read events with
    /// [`next_event`](Self::next_event).
    ///
    /// # Errors
    /// Connection errors, or the daemon refused.
    pub async fn subscribe(&mut self) -> io::Result<()> {
        match self.request(RequestBody::Subscribe).await? {
            ResponseBody::Ok => Ok(()),
            other => Err(io::Error::other(format!("subscribe refused: {other:?}"))),
        }
    }

    /// The next event after [`subscribe`](Self::subscribe); `None` when the daemon closed the
    /// connection.
    ///
    /// # Errors
    /// Connection errors or malformed events.
    pub async fn next_event(&mut self) -> io::Result<Option<Event>> {
        self.read_line().await
    }

    /// Read and parse one line; `None` at end of stream.
    async fn read_line<T: serde::de::DeserializeOwned>(&mut self) -> io::Result<Option<T>> {
        let mut line = String::new();
        if self.reader.read_line(&mut line).await? == 0 {
            return Ok(None);
        }
        Ok(Some(serde_json::from_str(&line)?))
    }
}

/// Error for a connection the daemon closed.
fn closed() -> io::Error {
    io::Error::new(io::ErrorKind::UnexpectedEof, "daemon closed the connection")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::UnixListener;

    /// A fake daemon answering `Status` with an error, then sending one event after `Subscribe`.
    #[tokio::test]
    async fn requests_and_events() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.sock");
        let listener = UnixListener::bind(&path).unwrap();
        tokio::spawn(async move {
            let (s, _) = listener.accept().await.unwrap();
            let (r, mut w) = s.into_split();
            let mut lines = BufReader::new(r).lines();
            while let Some(line) = lines.next_line().await.unwrap() {
                let req: Request = serde_json::from_str(&line).unwrap();
                let result = match req.body {
                    RequestBody::Subscribe => ResponseBody::Ok,
                    _ => ResponseBody::Error {
                        message: "nope".into(),
                    },
                };
                let mut out = serde_json::to_string(&Response { id: req.id, result }).unwrap();
                out.push('\n');
                w.write_all(out.as_bytes()).await.unwrap();
                if matches!(req.body, RequestBody::Subscribe) {
                    let ev = Event::MembersChanged { members: vec![] };
                    let mut out = serde_json::to_string(&ev).unwrap();
                    out.push('\n');
                    w.write_all(out.as_bytes()).await.unwrap();
                    return;
                }
            }
        });
        let mut c = Client::connect(&path).await.unwrap();
        assert_eq!(
            c.request(RequestBody::Status).await.unwrap(),
            ResponseBody::Error {
                message: "nope".into()
            }
        );
        c.subscribe().await.unwrap();
        assert_eq!(
            c.next_event().await.unwrap(),
            Some(Event::MembersChanged { members: vec![] })
        );
        assert_eq!(c.next_event().await.unwrap(), None);
    }
}
