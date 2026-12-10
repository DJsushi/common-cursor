//! Input events: the unit of everything sent from a sender to a receiver.

use serde::{Deserialize, Serialize};

/// A mouse button.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Button {
    /// Primary button.
    Left,
    /// Secondary button.
    Right,
    /// Wheel click.
    Middle,
    /// Side button "back".
    Back,
    /// Side button "forward".
    Forward,
    /// Any other button, as a Linux evdev `BTN_*` code.
    Other(u32 /* evdev BTN_* */),
}

/// Scroll axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Axis {
    /// Up/down.
    Vertical,
    /// Left/right.
    Horizontal,
}

/// One input event.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum InputEvent {
    /// Relative motion in logical px, already accelerated by the sender's OS.
    Motion {
        /// Horizontal delta.
        dx: f64,
        /// Vertical delta.
        dy: f64,
    },
    /// A button press or release.
    Button {
        /// Which button.
        button: Button,
        /// `true` = press.
        pressed: bool,
    },
    /// 120 = one wheel notch; positive = down/right; smooth scroll rounded to 120ths.
    Scroll {
        /// Which axis.
        axis: Axis,
        /// Amount in 120ths of a notch.
        value120: i32,
    },
    /// Linux evdev keycode (`KEY_*`) — the wire format on every OS.
    /// No modifier events: receivers derive modifier state from the key stream.
    Key {
        /// evdev `KEY_*` code.
        code: u32,
        /// `true` = press.
        pressed: bool,
    },
}
