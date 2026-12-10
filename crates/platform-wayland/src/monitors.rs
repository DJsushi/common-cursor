//! Monitor geometry from `wl_output` + `zxdg_output_v1`.
//!
//! The logical position and size from xdg-output are the compositor's global logical
//! coordinates, which is the same space the portals use for zones, cursor positions and libei
//! regions. That shared space is what "device-local coordinates" means on this platform.

use anyhow::Context as _;
use cc_core::Rect;
use smithay_client_toolkit::{
    delegate_registry,
    output::{OutputHandler, OutputState},
    reexports::client::{
        Connection, QueueHandle, globals::registry_queue_init, protocol::wl_output,
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
};

/// Dispatch state for the short-lived output query.
struct Outputs {
    /// Required by the registry delegate.
    registry: RegistryState,
    /// Collects output info, including xdg-output logical geometry.
    outputs: OutputState,
}

impl OutputHandler for Outputs {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl ProvidesRegistryState for Outputs {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers!(OutputState);
}

delegate_registry!(Outputs);
smithay_client_toolkit::delegate_dispatch2!(Outputs);

/// Connects to the Wayland display and returns every output's logical rect. Blocking.
pub(crate) fn query() -> anyhow::Result<Vec<Rect>> {
    let conn = Connection::connect_to_env().context("connecting to the Wayland display")?;
    let (globals, mut queue) = registry_queue_init(&conn).context("Wayland registry")?;
    let qh = queue.handle();
    let mut state = Outputs {
        registry: RegistryState::new(&globals),
        outputs: OutputState::new(&globals, &qh),
    };
    // First roundtrip: wl_output + xdg_output objects bound; second: their geometry events.
    for _ in 0..2 {
        queue.roundtrip(&mut state).context("Wayland roundtrip")?;
    }
    let mut rects = Vec::new();
    for output in state.outputs.outputs() {
        let Some(info) = state.outputs.info(&output) else {
            continue;
        };
        let (Some((x, y)), Some((w, h))) = (info.logical_position, info.logical_size) else {
            tracing::warn!("output {:?} has no xdg-output logical geometry", info.name);
            continue;
        };
        rects.push(Rect::new(x.into(), y.into(), w.into(), h.into()));
    }
    anyhow::ensure!(!rects.is_empty(), "the compositor reported no outputs");
    Ok(rects)
}
