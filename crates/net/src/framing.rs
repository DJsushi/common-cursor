//! Stream framing: `u32` little-endian length, then a `postcard` payload.
//!
//! Every stream of every protocol uses this, so a peer can never make us allocate more than
//! [`MAX_FRAME`] bytes for one message.

use serde::{Serialize, de::DeserializeOwned};
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Largest accepted payload in bytes. Real messages are far smaller (a big layout is a few KiB).
pub const MAX_FRAME: u32 = 1 << 20;

/// Framing errors.
#[derive(Debug, Error)]
pub enum FrameError {
    /// The stream failed.
    #[error("stream error: {0}")]
    Io(#[from] std::io::Error),
    /// A frame is larger than [`MAX_FRAME`].
    #[error("frame of {0} bytes exceeds the limit of {MAX_FRAME}")]
    TooLarge(u64),
    /// The payload is not a valid message.
    #[error("malformed frame: {0}")]
    Decode(#[from] postcard::Error),
}

/// Write one framed message.
///
/// # Errors
/// [`FrameError::TooLarge`] (nothing is written then), or the stream's error.
pub async fn write_frame<W, T>(w: &mut W, msg: &T) -> Result<(), FrameError>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let payload = postcard::to_stdvec(msg)?;
    let len = u32::try_from(payload.len())
        .ok()
        .filter(|&l| l <= MAX_FRAME)
        .ok_or(FrameError::TooLarge(payload.len() as u64))?;
    let mut buf = Vec::with_capacity(payload.len() + 4);
    buf.extend_from_slice(&len.to_le_bytes());
    buf.extend_from_slice(&payload);
    w.write_all(&buf).await?;
    w.flush().await?;
    Ok(())
}

/// Read one framed message; `Ok(None)` on a clean end of stream before a frame starts.
///
/// # Errors
/// [`FrameError::TooLarge`] before reading the payload, a decode error, or the stream's error
/// (including an end of stream in the middle of a frame).
pub async fn read_frame<R, T>(r: &mut R) -> Result<Option<T>, FrameError>
where
    R: AsyncRead + Unpin,
    T: DeserializeOwned,
{
    let mut len = [0u8; 4];
    // Read the first byte separately so a clean EOF is not an error.
    if r.read(&mut len[..1]).await? == 0 {
        return Ok(None);
    }
    r.read_exact(&mut len[1..]).await?;
    let len = u32::from_le_bytes(len);
    if len > MAX_FRAME {
        return Err(FrameError::TooLarge(u64::from(len)));
    }
    let mut payload = vec![0u8; len as usize];
    r.read_exact(&mut payload).await?;
    Ok(Some(postcard::from_bytes(&payload)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::{Hello, ToReceiver};
    use cc_core::{InputEvent, Point};

    #[tokio::test]
    async fn round_trip_several_frames() {
        let (mut a, mut b) = tokio::io::duplex(64);
        let hello = Hello {
            proto: 1,
            name: "alice".into(),
            color: [1, 2, 3],
        };
        let msgs = [
            ToReceiver::Enter {
                at: Point::new(1.5, -2.0),
            },
            ToReceiver::Input(InputEvent::Key {
                code: 30,
                pressed: true,
            }),
        ];
        let writer = {
            let hello = hello.clone();
            tokio::spawn(async move {
                write_frame(&mut a, &hello).await.unwrap();
                for m in &msgs {
                    write_frame(&mut a, m).await.unwrap();
                }
            })
        };
        assert_eq!(read_frame::<_, Hello>(&mut b).await.unwrap(), Some(hello));
        for m in &msgs {
            assert_eq!(
                read_frame::<_, ToReceiver>(&mut b).await.unwrap().as_ref(),
                Some(m)
            );
        }
        writer.await.unwrap();
        assert_eq!(read_frame::<_, ToReceiver>(&mut b).await.unwrap(), None);
    }

    #[tokio::test]
    async fn oversize_frame_is_rejected_on_read() {
        let mut bytes = (MAX_FRAME + 1).to_le_bytes().to_vec();
        bytes.extend_from_slice(&[0; 16]);
        let err = read_frame::<_, Hello>(&mut bytes.as_slice())
            .await
            .unwrap_err();
        assert!(matches!(err, FrameError::TooLarge(n) if n == u64::from(MAX_FRAME) + 1));
    }

    #[tokio::test]
    async fn oversize_frame_is_rejected_on_write() {
        let mut out = Vec::new();
        let big = Hello {
            proto: 1,
            name: "x".repeat(MAX_FRAME as usize + 1),
            color: [0; 3],
        };
        assert!(matches!(
            write_frame(&mut out, &big).await,
            Err(FrameError::TooLarge(_))
        ));
        assert_eq!(out, Vec::<u8>::new());
    }

    #[tokio::test]
    async fn truncated_frame_is_an_error() {
        let bytes = [10u8, 0, 0, 0, 1, 2];
        assert!(matches!(
            read_frame::<_, Hello>(&mut bytes.as_slice()).await,
            Err(FrameError::Io(_))
        ));
    }
}
