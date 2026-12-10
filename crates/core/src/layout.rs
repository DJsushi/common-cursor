//! The shared canvas: where every member's monitors sit relative to each other.
//!
//! The coordinator owns the one [`Layout`] of a session and mirrors it to every member, so
//! senders and receivers agree on where a cursor that leaves a screen ends up. Each device keeps
//! its own logical coordinate space (as its platform reports it); [`DeviceScreens::origin`]
//! places that space on the canvas.
//!
//! # Crossing rule
//!
//! A point leaving device D's monitors across a [`Barrier`] is moved 1 px further in the outward
//! direction and then [`resolve`](Layout::resolve)d. No device there → no crossing (clamp).
//! [`Layout::crossing`] implements it for both the sender (capture) and receiver (floor) side.

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{DeviceId, Edge, Point, Rect};

#[cfg(test)]
mod tests;

/// Two monitor edges this close (in px) count as touching.
pub const TOUCH_PX: f64 = 2.0;

/// How far past a barrier (in px) [`Layout::crossing`] looks for the neighbour. Covers the
/// 1 px crossing step plus the [`TOUCH_PX`] gap.
const CROSS_STEPS: u8 = 3;

/// One device's screens. `monitors` are in the device's own logical coordinates
/// (as reported by its Platform); `origin` places that coordinate space on the canvas.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct DeviceScreens {
    /// The device.
    pub device: DeviceId,
    /// Canvas position of the device's local `(0, 0)`.
    pub origin: Point,
    /// Monitors in device-local logical coordinates. May be empty before the first report.
    pub monitors: Vec<Rect>,
}

impl DeviceScreens {
    /// Monitors in canvas coordinates.
    fn canvas_monitors(&self) -> impl Iterator<Item = Rect> + '_ {
        self.monitors.iter().map(|m| m.offset(self.origin))
    }

    /// Bounding box of the local monitors, `None` without monitors.
    fn local_bounds(&self) -> Option<Rect> {
        bounds(self.monitors.iter().copied())
    }
}

/// The canvas of a session.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Layout {
    /// Bumped on every change; layout edits name the version they were based on.
    pub version: u64,
    /// Every device on the canvas, each at most once.
    pub devices: Vec<DeviceScreens>,
}

/// Segment of `device`'s screen border (device-local coords) that touches another device.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Barrier {
    /// Unique within one [`Layout::barriers`] result, starting at 1.
    pub id: u32,
    /// Which side of the device's monitor the segment is on.
    pub side: Edge,
    /// Segment start; `start` ≤ `end` along the segment.
    pub start: Point,
    /// Segment end (the exclusive monitor edge, like [`Rect::right`]).
    pub end: Point,
}

/// Why a layout or layout edit is invalid.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum LayoutError {
    /// The same device is listed twice.
    #[error("device {0} appears more than once")]
    DuplicateDevice(DeviceId),
    /// An origin or monitor contains NaN or infinity.
    #[error("non-finite number in the layout of device {0}")]
    NonFinite(DeviceId),
    /// A monitor with zero or negative width or height.
    #[error("device {0} has a monitor with no area")]
    EmptyMonitor(DeviceId),
    /// Monitors of two devices overlap.
    #[error("monitors of devices {0} and {1} overlap")]
    Overlap(DeviceId, DeviceId),
    /// The device is not on the canvas.
    #[error("device {0} is not in the layout")]
    UnknownDevice(DeviceId),
}

impl Layout {
    /// No overlapping monitors between devices, all numbers finite, ids unique.
    ///
    /// # Errors
    /// The first problem found.
    pub fn validate(&self) -> Result<(), LayoutError> {
        for (i, d) in self.devices.iter().enumerate() {
            if self.devices[..i].iter().any(|o| o.device == d.device) {
                return Err(LayoutError::DuplicateDevice(d.device));
            }
            if !d.origin.x.is_finite()
                || !d.origin.y.is_finite()
                || d.monitors.iter().any(|m| !m.is_finite())
            {
                return Err(LayoutError::NonFinite(d.device));
            }
            if d.monitors.iter().any(|m| m.w <= 0.0 || m.h <= 0.0) {
                return Err(LayoutError::EmptyMonitor(d.device));
            }
        }
        for (i, d) in self.devices.iter().enumerate() {
            for o in &self.devices[i + 1..] {
                if overlap(d, o) {
                    return Err(LayoutError::Overlap(d.device, o.device));
                }
            }
        }
        Ok(())
    }

    /// Which device's monitor contains this canvas point, and the point in that device's coords.
    ///
    /// ```
    /// use cc_core::{DeviceId, Point, Rect, layout::Layout};
    /// let mut layout = Layout::default();
    /// layout.place_new(DeviceId([1; 32]), vec![Rect::new(0.0, 0.0, 100.0, 100.0)]);
    /// layout.place_new(DeviceId([2; 32]), vec![Rect::new(0.0, 0.0, 100.0, 100.0)]);
    /// assert_eq!(
    ///     layout.resolve(Point::new(150.0, 10.0)),
    ///     Some((DeviceId([2; 32]), Point::new(50.0, 10.0)))
    /// );
    /// ```
    #[must_use]
    pub fn resolve(&self, canvas: Point) -> Option<(DeviceId, Point)> {
        self.devices.iter().find_map(|d| {
            d.canvas_monitors().any(|m| m.contains(canvas)).then(|| {
                (
                    d.device,
                    Point::new(canvas.x - d.origin.x, canvas.y - d.origin.y),
                )
            })
        })
    }

    /// Canvas position of a device-local point; `None` if the device is not on the canvas.
    #[must_use]
    pub fn to_canvas(&self, device: DeviceId, local: Point) -> Option<Point> {
        self.screens(device)
            .map(|d| Point::new(local.x + d.origin.x, local.y + d.origin.y))
    }

    /// The entry of `device`, if present.
    #[must_use]
    pub fn screens(&self, device: DeviceId) -> Option<&DeviceScreens> {
        self.devices.iter().find(|d| d.device == device)
    }

    /// Border segments of `device` that touch other devices (touching = within 2 px).
    ///
    /// One barrier per (own monitor, neighbour monitor, side) pair whose edges touch and overlap
    /// with positive length. Ids are numbered from 1 in a deterministic order.
    #[must_use]
    pub fn barriers(&self, device: DeviceId) -> Vec<Barrier> {
        let Some(me) = self.screens(device) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for m in me.canvas_monitors() {
            for other in self.devices.iter().filter(|d| d.device != device) {
                for n in other.canvas_monitors() {
                    for side in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
                        if let Some((start, end)) = touching(&m, &n, side) {
                            let local = |p: Point| Point::new(p.x - me.origin.x, p.y - me.origin.y);
                            out.push(Barrier {
                                id: u32::try_from(out.len() + 1).unwrap_or(u32::MAX),
                                side,
                                start: local(start),
                                end: local(end),
                            });
                        }
                    }
                }
            }
        }
        out
    }

    /// The crossing rule (see the module docs) applied to `at`, a device-local point of `device`
    /// at or just outside one of its barriers.
    ///
    /// `at` counts as crossing a barrier when it lies on the barrier's segment and at most 1 px
    /// inside the edge (capture backends may report the last pixel). Returns the device the point
    /// lands on and the canvas point, or `None` (no crossing: clamp).
    #[must_use]
    pub fn crossing(&self, device: DeviceId, at: Point) -> Option<(DeviceId, Point)> {
        let origin = self.screens(device)?.origin;
        for b in self.barriers(device) {
            let out = b.side.outward();
            // Coordinates relative to the barrier: `line` across it, `along` it.
            let (line, pos, along, lo, hi) = match b.side {
                Edge::Left | Edge::Right => (b.start.x, at.x, at.y, b.start.y, b.end.y),
                Edge::Top | Edge::Bottom => (b.start.y, at.y, at.x, b.start.x, b.end.x),
            };
            let sign = out.x + out.y;
            let past = (pos - line) * sign;
            if past < -1.0 || along < lo || along >= hi {
                continue;
            }
            for step in 1..=CROSS_STEPS {
                let d = past.max(0.0) + f64::from(step);
                let local = match b.side {
                    Edge::Left | Edge::Right => Point::new(line + sign * d, at.y),
                    Edge::Top | Edge::Bottom => Point::new(at.x, line + sign * d),
                };
                let canvas = Point::new(local.x + origin.x, local.y + origin.y);
                if let Some((target, _)) = self.resolve(canvas)
                    && target != device
                {
                    return Some((target, canvas));
                }
            }
        }
        None
    }

    /// Add a device: right of the right-most device, top-aligned. Bumps version.
    ///
    /// A device that is already present keeps its slot and only gets new monitors
    /// (like [`update_monitors`](Self::update_monitors)).
    pub fn place_new(&mut self, device: DeviceId, monitors: Vec<Rect>) {
        if self.screens(device).is_some() {
            self.update_monitors(device, monitors);
            return;
        }
        let mut entry = DeviceScreens {
            device,
            origin: Point::new(0.0, 0.0),
            monitors,
        };
        entry.origin = self.free_origin(&entry);
        self.devices.push(entry);
        self.version += 1;
    }

    /// Replace a device's monitors (hotplug / first report), keeping its origin. Bumps version.
    ///
    /// If the new monitors would overlap another device, the device is moved right of the
    /// right-most device instead (as [`place_new`](Self::place_new) would). Unknown devices are
    /// ignored.
    pub fn update_monitors(&mut self, device: DeviceId, monitors: Vec<Rect>) {
        let Some(i) = self.devices.iter().position(|d| d.device == device) else {
            return;
        };
        let mut entry = self.devices.remove(i);
        entry.monitors = monitors;
        if self.devices.iter().any(|o| overlap(&entry, o)) {
            entry.origin = self.free_origin(&entry);
        }
        self.devices.insert(i, entry);
        self.version += 1;
    }

    /// Move a device; rejects overlaps. Bumps version.
    ///
    /// # Errors
    /// [`LayoutError::UnknownDevice`], [`LayoutError::NonFinite`] or [`LayoutError::Overlap`];
    /// the layout is unchanged then.
    pub fn move_device(&mut self, device: DeviceId, origin: Point) -> Result<(), LayoutError> {
        let Some(entry) = self.screens(device) else {
            return Err(LayoutError::UnknownDevice(device));
        };
        if !origin.x.is_finite() || !origin.y.is_finite() {
            return Err(LayoutError::NonFinite(device));
        }
        let moved = DeviceScreens {
            origin,
            ..entry.clone()
        };
        if let Some(o) = self
            .devices
            .iter()
            .find(|o| o.device != device && overlap(&moved, o))
        {
            return Err(LayoutError::Overlap(device, o.device));
        }
        if let Some(d) = self.devices.iter_mut().find(|d| d.device == device) {
            d.origin = origin;
        }
        self.version += 1;
        Ok(())
    }

    /// Snap helper for UIs: nudge `origin` so the device touches its nearest neighbour edge
    /// when within `radius` px.
    ///
    /// Only edges that would share a segment of positive length are considered; the single
    /// smallest nudge (horizontal or vertical) wins. Returns `origin` unchanged otherwise.
    #[must_use]
    pub fn snap(&self, device: DeviceId, origin: Point, radius: f64) -> Point {
        let Some(me) = self.screens(device) else {
            return origin;
        };
        let mut best: Option<Point> = None;
        let mut consider = |nudge: Point| {
            let len = nudge.x.abs() + nudge.y.abs();
            if len <= radius && best.is_none_or(|b| len < b.x.abs() + b.y.abs()) {
                best = Some(nudge);
            }
        };
        for m in me.monitors.iter().map(|m| m.offset(origin)) {
            for n in self
                .devices
                .iter()
                .filter(|d| d.device != device)
                .flat_map(DeviceScreens::canvas_monitors)
            {
                if m.y.max(n.y) < m.bottom().min(n.bottom()) {
                    consider(Point::new(n.x - m.right(), 0.0));
                    consider(Point::new(n.right() - m.x, 0.0));
                }
                if m.x.max(n.x) < m.right().min(n.right()) {
                    consider(Point::new(0.0, n.y - m.bottom()));
                    consider(Point::new(0.0, n.bottom() - m.y));
                }
            }
        }
        best.map_or(origin, |b| Point::new(origin.x + b.x, origin.y + b.y))
    }

    /// Remove a device from the canvas. Bumps version if it was present.
    pub fn remove(&mut self, device: DeviceId) {
        let before = self.devices.len();
        self.devices.retain(|d| d.device != device);
        if self.devices.len() != before {
            self.version += 1;
        }
    }

    /// Origin that puts `entry` right of the right-most other device, top-aligned with it.
    fn free_origin(&self, entry: &DeviceScreens) -> Point {
        let own = entry
            .local_bounds()
            .unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0));
        let rightmost = self
            .devices
            .iter()
            .filter(|d| d.device != entry.device)
            .filter_map(|d| bounds(d.canvas_monitors()))
            .max_by(|a, b| a.right().total_cmp(&b.right()));
        match rightmost {
            Some(r) => Point::new(r.right() - own.x, r.y - own.y),
            None => Point::new(-own.x, -own.y),
        }
    }
}

/// Whether any monitor of `a` overlaps any monitor of `b`.
fn overlap(a: &DeviceScreens, b: &DeviceScreens) -> bool {
    a.canvas_monitors()
        .any(|m| b.canvas_monitors().any(|n| m.overlaps(&n)))
}

/// Bounding box of some rects, `None` if there are none.
fn bounds(rects: impl Iterator<Item = Rect>) -> Option<Rect> {
    rects.reduce(|a, b| {
        let x = a.x.min(b.x);
        let y = a.y.min(b.y);
        Rect::new(
            x,
            y,
            a.right().max(b.right()) - x,
            a.bottom().max(b.bottom()) - y,
        )
    })
}

/// The segment (canvas coords, on `m`'s edge) where `m`'s `side` touches `n`, if any.
fn touching(m: &Rect, n: &Rect, side: Edge) -> Option<(Point, Point)> {
    let (gap, line, lo, hi) = match side {
        Edge::Right => (
            n.x - m.right(),
            m.right(),
            m.y.max(n.y),
            m.bottom().min(n.bottom()),
        ),
        Edge::Left => (
            m.x - n.right(),
            m.x,
            m.y.max(n.y),
            m.bottom().min(n.bottom()),
        ),
        Edge::Bottom => (
            n.y - m.bottom(),
            m.bottom(),
            m.x.max(n.x),
            m.right().min(n.right()),
        ),
        Edge::Top => (
            m.y - n.bottom(),
            m.y,
            m.x.max(n.x),
            m.right().min(n.right()),
        ),
    };
    if gap.abs() > TOUCH_PX || hi <= lo {
        return None;
    }
    Some(match side {
        Edge::Left | Edge::Right => (Point::new(line, lo), Point::new(line, hi)),
        Edge::Top | Edge::Bottom => (Point::new(lo, line), Point::new(hi, line)),
    })
}
