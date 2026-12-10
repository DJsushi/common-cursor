//! Wayland platform for common-cursor.
//!
//! M1 targets KDE Plasma 6 (and GNOME ≥ 45) through XDG desktop portals, which are the only
//! compositor-neutral way for an unprivileged app to grab and synthesize input on Wayland:
//!
//! - capture: the `InputCapture` portal arms pointer barriers; captured input arrives over a
//!   libei receiver connection ([`Capture`]),
//! - injection: the `RemoteDesktop` portal hands out a libei sender connection
//!   ([`Inject`]),
//! - monitors: `wl_output` + `zxdg_output_v1` logical geometry.
//!
//! All three use the compositor's global logical coordinate space, which is this platform's
//! device-local space. Portal restore tokens are kept in `$XDG_STATE_HOME/common-cursor/` so the
//! permission dialogs appear only once. See PLAN.md §5.3 and the crate README for manual tests.

mod capture;
mod convert;
mod inject;
mod monitors;
mod token;

use async_trait::async_trait;
use cc_core::{
    Rect,
    platform::{Capture, Inject, Platform},
};

/// Runs `task` on a new thread with its own single-threaded tokio runtime.
///
/// reis' event stream is not `Send`, so each backend lives on its own thread and talks to its
/// `Send` handle over channels (PLAN.md §3.2). Each backend also opens its own session-bus
/// connection: ashpd's shared one would die with whichever backend thread created it.
fn spawn_backend<F, Fut>(name: &str, task: F) -> anyhow::Result<()>
where
    F: FnOnce() -> Fut + Send + 'static,
    Fut: Future<Output = ()>,
{
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || runtime.block_on(task()))?;
    Ok(())
}

/// The portal-based Wayland [`Platform`].
struct WaylandPortal;

#[async_trait]
impl Platform for WaylandPortal {
    fn name(&self) -> &'static str {
        "wayland-portal"
    }

    async fn monitors(&self) -> anyhow::Result<Vec<Rect>> {
        tokio::task::spawn_blocking(monitors::query).await?
    }

    async fn capture(&self) -> anyhow::Result<Box<dyn Capture>> {
        Ok(Box::new(capture::PortalCapture::start().await?))
    }

    async fn inject(&self) -> anyhow::Result<Box<dyn Inject>> {
        Ok(Box::new(inject::PortalInject::start().await?))
    }
}

/// Cheap runtime check: returns the Wayland portal platform when a Wayland session is running.
///
/// Only checks `WAYLAND_DISPLAY`; whether the portals are actually present shows when
/// [`Platform::capture`] or [`Platform::inject`] fails with a clear error. Async callers must
/// use the returned platform inside a tokio runtime.
#[must_use]
pub fn detect() -> Option<Box<dyn Platform>> {
    std::env::var_os("WAYLAND_DISPLAY").filter(|v| !v.is_empty())?;
    Some(Box::new(WaylandPortal))
}
