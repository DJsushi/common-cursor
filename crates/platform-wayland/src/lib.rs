//! Wayland platform for common-cursor (stub; implemented by M1 Agent 3).
//!
//! M1 targets KDE Plasma 6 (and GNOME ≥ 45) through the XDG `InputCapture` portal + libei for
//! capture and the `RemoteDesktop` portal + libei for injection. See PLAN.md §5.3 and §13.

use cc_core::platform::Platform;

/// Cheap runtime check: returns the Wayland portal platform if this desktop supports it.
///
/// Always `None` until implemented.
#[must_use]
pub fn detect() -> Option<Box<dyn Platform>> {
    None
}
