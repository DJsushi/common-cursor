//! Wayland side of the overlay: one wlr-layer-shell surface per output.
//!
//! Each surface sits on the `overlay` layer, covers its whole output, takes no keyboard focus
//! and has an empty input region, so clicks and pointer motion fall through to what is below.
//! The pixels come from [`crate::render`]; this module only owns surfaces and buffers.
//!
//! Buffers use the output's integer scale factor; fractional scaling is not handled (the
//! compositor scales the buffer, so ghosts are slightly soft there).

use std::sync::mpsc::Receiver;

use anyhow::Context as _;
use cc_core::{Ghost, Point};
use fontdue::Font;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, Region},
    delegate_dispatch2, delegate_registry,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{
            EventLoop,
            channel::{self, Event},
        },
        calloop_wayland_source::WaylandSource,
        client::{
            Connection, QueueHandle,
            globals::registry_queue_init,
            protocol::{wl_output, wl_shm, wl_surface},
        },
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    shell::{
        WaylandSurface,
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
    },
    shm::{Shm, ShmHandler, slot::SlotPool},
};

use crate::render;

/// What was last drawn on a surface; an identical request is skipped.
#[derive(PartialEq)]
struct Drawn {
    /// Output position in device-local logical px.
    origin: Point,
    /// Surface size in logical px.
    size: (u32, u32),
    /// Buffer scale.
    scale: u32,
    /// Ghosts that were on this output.
    ghosts: Vec<Ghost>,
}

/// One overlay surface, bound to one output.
struct OutSurface {
    /// The output it covers.
    output: wl_output::WlOutput,
    /// The layer surface.
    layer: LayerSurface,
    /// Size from the first `configure`; `None` until the compositor has mapped the surface.
    size: Option<(u32, u32)>,
    /// Last drawn state.
    drawn: Option<Drawn>,
}

/// All overlay state, the `calloop` data.
struct App {
    /// Registry bookkeeping.
    registry_state: RegistryState,
    /// Known outputs and their logical geometry.
    output_state: OutputState,
    /// `wl_compositor`.
    compositor: CompositorState,
    /// `wl_shm`.
    shm: Shm,
    /// wlr-layer-shell.
    layer_shell: LayerShell,
    /// Shared-memory pool for all surfaces.
    pool: SlotPool,
    /// Label font.
    font: Font,
    /// Latest ghost list from the daemon.
    ghosts: Vec<Ghost>,
    /// `ghosts` changed since the last redraw.
    dirty: bool,
    /// Surfaces, one per output.
    surfaces: Vec<OutSurface>,
    /// Set when the ghost channel closed.
    exit: bool,
}

/// Runs the overlay; see [`crate::run`].
pub(crate) fn run(rx: Receiver<Vec<Ghost>>) -> anyhow::Result<()> {
    let font = render::load_font()?;
    let conn =
        Connection::connect_to_env().context("no Wayland compositor to draw the overlay on")?;
    let (globals, queue) = registry_queue_init::<App>(&conn).context("Wayland registry")?;
    let qh = queue.handle();
    let compositor = CompositorState::bind(&globals, &qh).context("wl_compositor missing")?;
    let layer_shell = LayerShell::bind(&globals, &qh).map_err(|e| {
        anyhow::anyhow!("compositor has no wlr-layer-shell, no overlay possible: {e}")
    })?;
    let shm = Shm::bind(&globals, &qh).context("wl_shm missing")?;
    let pool = SlotPool::new(1 << 20, &shm).context("shm pool")?;

    let mut app = App {
        registry_state: RegistryState::new(&globals),
        output_state: OutputState::new(&globals, &qh),
        compositor,
        shm,
        layer_shell,
        pool,
        font,
        ghosts: Vec::new(),
        dirty: false,
        surfaces: Vec::new(),
        exit: false,
    };

    let mut event_loop = EventLoop::<App>::try_new().context("event loop")?;
    let handle = event_loop.handle();
    WaylandSource::new(conn, queue)
        .insert(handle.clone())
        .map_err(|e| anyhow::anyhow!("cannot watch the Wayland socket: {e}"))?;
    // `std::sync::mpsc` cannot be polled by calloop, so a helper thread forwards the lists.
    // Dropping its sender (when `rx` closes) is the shutdown signal.
    let (tx, chan) = channel::channel();
    std::thread::spawn(move || {
        for list in rx {
            if tx.send(list).is_err() {
                break;
            }
        }
    });
    handle
        .insert_source(chan, |ev, (), app| match ev {
            Event::Msg(list) => {
                app.ghosts = list;
                app.dirty = true;
            }
            Event::Closed => app.exit = true,
        })
        .map_err(|e| anyhow::anyhow!("cannot watch the ghost channel: {e}"))?;

    let signal = event_loop.get_signal();
    event_loop
        .run(None, &mut app, |app| {
            if app.dirty {
                app.dirty = false;
                app.redraw();
            }
            if app.exit {
                signal.stop();
            }
        })
        .context("overlay event loop")
}

impl App {
    /// Creates the overlay surface for `output`.
    fn add_output(&mut self, qh: &QueueHandle<Self>, output: wl_output::WlOutput) {
        if self.surfaces.iter().any(|s| s.output == output) {
            return;
        }
        let surface = self.compositor.create_surface(qh);
        let layer = self.layer_shell.create_layer_surface(
            qh,
            surface,
            Layer::Overlay,
            Some("common-cursor-overlay"),
            Some(&output),
        );
        layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        layer.set_size(0, 0);
        // -1: do not move other windows, extend over panels.
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        // An empty (not absent) input region makes the surface click-through.
        if let Ok(empty) = Region::new(&self.compositor) {
            layer.wl_surface().set_input_region(Some(empty.wl_region()));
        }
        layer.commit();
        self.surfaces.push(OutSurface {
            output,
            layer,
            size: None,
            drawn: None,
        });
    }

    /// Redraws every mapped surface whose content would change.
    fn redraw(&mut self) {
        for idx in 0..self.surfaces.len() {
            self.draw(idx);
        }
    }

    /// Draws surface `i` unless it already shows exactly this.
    fn draw(&mut self, idx: usize) {
        let surf = &self.surfaces[idx];
        let (Some(size), Some(info)) = (surf.size, self.output_state.info(&surf.output)) else {
            return;
        };
        let (ox, oy) = info.logical_position.unwrap_or(info.location);
        let origin = Point::new(f64::from(ox), f64::from(oy));
        let scale = u32::try_from(info.scale_factor).unwrap_or(1).max(1);
        let ghosts = render::ghosts_on(&self.ghosts, origin, size);
        let state = Drawn {
            origin,
            size,
            scale,
            ghosts,
        };
        if surf.drawn.as_ref() == Some(&state) {
            return;
        }
        let Some(pixmap) = render::render(&self.font, &state.ghosts, origin, size, scale) else {
            return;
        };
        let (pw, ph) = (pixmap.width(), pixmap.height());
        let (Ok(wi), Ok(hi)) = (i32::try_from(pw), i32::try_from(ph)) else {
            return;
        };
        let created = self
            .pool
            .create_buffer(wi, hi, wi * 4, wl_shm::Format::Argb8888);
        let Ok((buffer, canvas)) = created else {
            tracing_free_warn("overlay: cannot allocate a buffer");
            return;
        };
        // tiny-skia is premultiplied RGBA; Argb8888 is premultiplied BGRA in memory.
        let (dst, _) = canvas.as_chunks_mut::<4>();
        let (src, _) = pixmap.data().as_chunks::<4>();
        for (d, s) in dst.iter_mut().zip(src) {
            *d = [s[2], s[1], s[0], s[3]];
        }
        let surface = surf.layer.wl_surface();
        surface.set_buffer_scale(i32::try_from(scale).unwrap_or(1));
        surface.damage_buffer(0, 0, wi, hi);
        if buffer.attach_to(surface).is_ok() {
            surf.layer.commit();
            self.surfaces[idx].drawn = Some(state);
        }
    }
}

/// The overlay has no logging dependency; stderr is the daemon's log in the foreground.
#[allow(clippy::print_stderr)]
fn tracing_free_warn(msg: &str) {
    eprintln!("{msg}");
}

impl CompositorHandler for App {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: i32,
    ) {
        self.dirty = true;
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }

    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(&mut self, _: &Connection, qh: &QueueHandle<Self>, output: wl_output::WlOutput) {
        self.add_output(qh, output);
    }

    fn update_output(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        // Logical geometry arrives after `new_output` and may change later (layout edits).
        self.add_output(qh, output);
        self.dirty = true;
    }

    fn output_destroyed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        self.surfaces.retain(|s| s.output != output);
    }
}

impl LayerShellHandler for App {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        self.surfaces.retain(|s| &s.layer != layer);
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        if let Some(s) = self.surfaces.iter_mut().find(|s| &s.layer == layer) {
            let (w, h) = configure.new_size;
            if w > 0 && h > 0 && s.size != Some((w, h)) {
                s.size = Some((w, h));
                s.drawn = None;
            }
            // Every configure must be answered by a commit; also maps the surface the first time.
            s.drawn = None;
        }
        self.dirty = true;
    }
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

delegate_registry!(App);
delegate_dispatch2!(App);

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState];
}
