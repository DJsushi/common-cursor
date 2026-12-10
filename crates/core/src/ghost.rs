//! Ghost cursors: senders present on a receiver that do not own its floor.

use crate::{DeviceId, Point};

/// One ghost cursor to draw on the overlay.
#[derive(Clone, Debug, PartialEq)]
pub struct Ghost {
    /// The sender.
    pub id: DeviceId,
    /// Label drawn next to the cursor.
    pub name: String,
    /// Cursor color (RGB).
    pub color: [u8; 3],
    /// Position in the receiver's device-local coordinates.
    pub at: Point,
}
