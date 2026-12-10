//! A framed bidirectional stream bridged into a pair of channels.
//!
//! Both protocols use exactly one bi stream per connection, kept open. Turning it into channels
//! lets the daemon treat remote peers and the in-process coordinator the same way, and keeps all
//! QUIC handling in this crate. Dropping [`Link::tx`] finishes the stream (after flushing) and
//! closes the connection; [`Link::rx`] ends when the peer goes away (closed, or silent for the
//! idle timeout).

use std::time::Duration;

use anyhow::{Context, bail};
use cc_core::DeviceId;
use iroh::endpoint::{Connection, PathEvent, RecvStream, SendStream, VarInt};
use iroh::{Endpoint, EndpointAddr};
use n0_future::StreamExt;
use serde::{Serialize, de::DeserializeOwned};
use tokio::sync::mpsc;
use tracing::{debug, info, warn};

use crate::endpoint::device_id;
use crate::framing::{read_frame, write_frame};
use crate::wire::{Hello, PROTO_VERSION};

/// How long a closing link waits for the peer to acknowledge the last frames.
const FLUSH_TIMEOUT: Duration = Duration::from_secs(1);

/// The open stream to one peer.
#[derive(Debug)]
pub struct Link<In, Out> {
    /// The authenticated peer.
    pub peer: DeviceId,
    /// The peer's [`Hello`].
    pub hello: Hello,
    /// The QUIC connection (`None` for in-process links).
    pub conn: Option<Connection>,
    /// Messages to the peer. Drop it to close the link.
    pub tx: mpsc::UnboundedSender<Out>,
    /// Messages from the peer; ends when the peer is gone.
    pub rx: mpsc::UnboundedReceiver<In>,
}

impl<In, Out> Link<In, Out> {
    /// Two in-process links talking to each other (no networking), e.g. the host's own daemon
    /// and its embedded coordinator.
    #[must_use]
    pub fn pair(a: (DeviceId, Hello), b: (DeviceId, Hello)) -> (Link<In, Out>, Link<Out, In>) {
        let (a_tx, b_rx) = mpsc::unbounded_channel();
        let (b_tx, a_rx) = mpsc::unbounded_channel();
        (
            Link {
                peer: b.0,
                hello: b.1,
                conn: None,
                tx: a_tx,
                rx: a_rx,
            },
            Link {
                peer: a.0,
                hello: a.1,
                conn: None,
                tx: b_tx,
                rx: b_rx,
            },
        )
    }
}

/// Dial `addr` on `alpn`, exchange [`Hello`]s and bridge the stream.
///
/// # Errors
/// Connection failures or a protocol version mismatch.
pub async fn connect<In, Out>(
    ep: &Endpoint,
    addr: EndpointAddr,
    alpn: &[u8],
    hello: &Hello,
) -> anyhow::Result<Link<In, Out>>
where
    In: DeserializeOwned + Send + 'static,
    Out: Serialize + Send + Sync + 'static,
{
    let conn = ep.connect(addr, alpn).await?;
    let (mut send, mut recv) = conn.open_bi().await?;
    write_frame(&mut send, hello).await?;
    let theirs = read_hello(&conn, &mut recv).await?;
    Ok(bridge(conn, send, recv, theirs))
}

/// Accept the stream of an incoming connection, exchange [`Hello`]s and bridge it.
///
/// # Errors
/// Stream failures or a protocol version mismatch.
pub async fn accept<In, Out>(conn: Connection, hello: &Hello) -> anyhow::Result<Link<In, Out>>
where
    In: DeserializeOwned + Send + 'static,
    Out: Serialize + Send + Sync + 'static,
{
    let (mut send, mut recv) = conn.accept_bi().await?;
    let theirs = read_hello(&conn, &mut recv).await?;
    write_frame(&mut send, hello).await?;
    Ok(bridge(conn, send, recv, theirs))
}

/// Read the peer's [`Hello`]; closes the connection on a version mismatch.
async fn read_hello(conn: &Connection, recv: &mut RecvStream) -> anyhow::Result<Hello> {
    let hello: Hello = read_frame(recv)
        .await?
        .context("stream ended before Hello")?;
    if hello.proto != PROTO_VERSION {
        warn!(
            peer = %device_id(conn.remote_id()),
            theirs = hello.proto,
            ours = PROTO_VERSION,
            "protocol version mismatch, closing"
        );
        conn.close(VarInt::from_u32(1), b"protocol version mismatch");
        bail!(
            "peer speaks protocol {} but we speak {PROTO_VERSION}",
            hello.proto
        );
    }
    Ok(hello)
}

/// Spawn the reader and writer tasks of a stream.
fn bridge<In, Out>(
    conn: Connection,
    mut send: SendStream,
    mut recv: RecvStream,
    hello: Hello,
) -> Link<In, Out>
where
    In: DeserializeOwned + Send + 'static,
    Out: Serialize + Send + Sync + 'static,
{
    let peer = device_id(conn.remote_id());
    let (in_tx, in_rx) = mpsc::unbounded_channel();
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Out>();
    tokio::spawn(async move {
        loop {
            match read_frame::<_, In>(&mut recv).await {
                Ok(Some(msg)) => {
                    if in_tx.send(msg).is_err() {
                        break;
                    }
                }
                Ok(None) => break,
                Err(e) => {
                    debug!(%peer, "link read ended: {e}");
                    break;
                }
            }
        }
    });
    let writer_conn = conn.clone();
    tokio::spawn(async move {
        while let Some(msg) = out_rx.recv().await {
            if let Err(e) = write_frame(&mut send, &msg).await {
                debug!(%peer, "link write failed: {e}");
                writer_conn.close(VarInt::from_u32(2), b"write failed");
                return;
            }
        }
        // The owner dropped the link: flush, then close the connection.
        if send.finish().is_ok() {
            let _ = tokio::time::timeout(FLUSH_TIMEOUT, send.stopped()).await;
        }
        writer_conn.close(VarInt::from_u32(0), b"bye");
    });
    Link {
        peer,
        hello,
        conn: Some(conn),
        tx: out_tx,
        rx: in_rx,
    }
}

/// The selected path of `conn`: `(is_relay, rtt)`.
#[must_use]
pub fn selected_path(conn: &Connection) -> Option<(bool, Duration)> {
    conn.paths()
        .iter()
        .find(iroh::endpoint::Path::is_selected)
        .map(|p| (p.is_relay(), p.rtt()))
}

/// Call `report(is_relay, rtt)` now and whenever the selected path of `conn` changes, logging
/// each change. Runs until the connection closes; does not keep it alive.
pub fn watch_paths<F>(conn: &Connection, mut report: F)
where
    F: FnMut(bool, Option<Duration>) + Send + 'static,
{
    let peer = device_id(conn.remote_id());
    let weak = conn.weak_handle();
    let mut events = conn.path_events();
    let mut emit = move |conn: Option<Connection>| {
        if let Some((relay, rtt)) = conn.as_ref().and_then(selected_path) {
            info!(%peer, path = if relay { "relay" } else { "direct" }, ?rtt, "path selected");
            report(relay, Some(rtt));
        }
    };
    emit(Some(conn.clone()));
    tokio::spawn(async move {
        while let Some(ev) = events.next().await {
            if matches!(ev, PathEvent::Selected { .. } | PathEvent::Lagged { .. }) {
                emit(weak.upgrade());
            }
        }
    });
}
