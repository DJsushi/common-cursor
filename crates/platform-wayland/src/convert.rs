//! Pure conversions between `cc-core` types and what the portals and libei speak.
//!
//! Kept free of D-Bus and sockets so every mapping is unit-tested: barrier rounding and clipping,
//! evdev button codes, scroll units and the absolute-pointer region choice for `warp`.

use cc_core::{Axis, Button, Edge, Point, Rect, layout::Barrier};

/// evdev `BTN_LEFT`.
const BTN_LEFT: u32 = 0x110;
/// evdev `BTN_RIGHT`.
const BTN_RIGHT: u32 = 0x111;
/// evdev `BTN_MIDDLE`.
const BTN_MIDDLE: u32 = 0x112;
/// evdev `BTN_SIDE`: the usual "back" thumb button.
const BTN_SIDE: u32 = 0x113;
/// evdev `BTN_EXTRA`: the usual "forward" thumb button.
const BTN_EXTRA: u32 = 0x114;

/// Logical px of smooth scrolling that make one wheel notch (120 units).
///
/// libinput reports one wheel click as 15° and compositors map that to 15 px of smooth scroll.
pub(crate) const PX_PER_NOTCH: f64 = 15.0;

/// A portal pointer barrier: integer, inclusive end points `(x1, y1, x2, y2)` on a zone edge.
pub(crate) type PortalBarrier = (i32, i32, i32, i32);

/// The evdev `BTN_*` code libei uses for `button`.
pub(crate) fn button_to_evdev(button: Button) -> u32 {
    match button {
        Button::Left => BTN_LEFT,
        Button::Right => BTN_RIGHT,
        Button::Middle => BTN_MIDDLE,
        Button::Back => BTN_SIDE,
        Button::Forward => BTN_EXTRA,
        Button::Other(code) => code,
    }
}

/// The [`Button`] for an evdev `BTN_*` code received from libei.
pub(crate) fn button_from_evdev(code: u32) -> Button {
    match code {
        BTN_LEFT => Button::Left,
        BTN_RIGHT => Button::Right,
        BTN_MIDDLE => Button::Middle,
        BTN_SIDE => Button::Back,
        BTN_EXTRA => Button::Forward,
        other => Button::Other(other),
    }
}

/// Turns libei scroll events of one frame into [`InputEvent::Scroll`](cc_core::InputEvent) values.
///
/// Wheels send both a discrete value (already in 120ths) and a smooth delta for the same click;
/// the discrete one wins within a frame. Touchpads send only smooth deltas, which are converted
/// with [`PX_PER_NOTCH`] and rounded; the rounding remainder is carried to the next frame so slow
/// scrolling is not lost.
#[derive(Debug, Default)]
pub(crate) struct ScrollAccumulator {
    /// Smooth px seen in the current frame, (x, y).
    smooth: (f64, f64),
    /// Discrete 120ths seen in the current frame, (x, y); `None` when the frame had none.
    discrete: (Option<i32>, Option<i32>),
    /// Unsent fraction of a 120th from earlier frames, (x, y).
    remainder: (f64, f64),
}

impl ScrollAccumulator {
    /// Records a smooth scroll delta in logical px.
    pub(crate) fn smooth(&mut self, dx: f64, dy: f64) {
        self.smooth.0 += dx;
        self.smooth.1 += dy;
    }

    /// Records a discrete scroll in 120ths of a notch.
    pub(crate) fn discrete(&mut self, dx: i32, dy: i32) {
        if dx != 0 {
            self.discrete.0 = Some(self.discrete.0.unwrap_or(0) + dx);
        }
        if dy != 0 {
            self.discrete.1 = Some(self.discrete.1.unwrap_or(0) + dy);
        }
    }

    /// Ends the frame: returns the non-zero scroll amounts as `(axis, value120)`.
    pub(crate) fn frame(&mut self) -> Vec<(Axis, i32)> {
        let x = Self::axis(self.discrete.0, self.smooth.0, &mut self.remainder.0);
        let y = Self::axis(self.discrete.1, self.smooth.1, &mut self.remainder.1);
        self.smooth = (0.0, 0.0);
        self.discrete = (None, None);
        [(Axis::Horizontal, x), (Axis::Vertical, y)]
            .into_iter()
            .filter(|(_, v)| *v != 0)
            .collect()
    }

    /// One axis of [`Self::frame`].
    fn axis(discrete: Option<i32>, smooth: f64, remainder: &mut f64) -> i32 {
        if let Some(d) = discrete {
            *remainder = 0.0;
            return d;
        }
        let total = smooth * 120.0 / PX_PER_NOTCH + *remainder;
        let whole = total.round();
        *remainder = total - whole;
        // Scroll amounts are tiny; the cast cannot overflow in practice and saturates otherwise.
        #[allow(clippy::cast_possible_truncation)]
        let whole = whole as i32;
        whole
    }
}

/// Rounds a finite `f64` to `i32`, saturating.
#[allow(clippy::cast_possible_truncation)]
fn round_i32(v: f64) -> i32 {
    v.round() as i32
}

/// A zone's edges as integers: `(left, top, right, bottom)`, right/bottom exclusive.
fn int_edges(z: &Rect) -> (i32, i32, i32, i32) {
    (
        round_i32(z.x),
        round_i32(z.y),
        round_i32(z.right()),
        round_i32(z.bottom()),
    )
}

/// Maps layout barriers onto the portal's pointer barriers.
///
/// Portal barriers are integer segments with inclusive end points that must lie on an edge of
/// one zone (the portal's name for a monitor), so each barrier is rounded and clipped to every
/// zone whose matching edge it lies on. A barrier on no zone edge yields nothing (the portal
/// would reject it). Right/bottom barriers sit on the exclusive edge (`x + width`), as the portal
/// spec's examples do.
pub(crate) fn portal_barriers(barriers: &[Barrier], zones: &[Rect]) -> Vec<PortalBarrier> {
    let mut out = Vec::new();
    for b in barriers {
        let vertical = matches!(b.side, Edge::Left | Edge::Right);
        let (line, lo, hi) = if vertical {
            (
                round_i32(b.start.x),
                round_i32(b.start.y),
                round_i32(b.end.y),
            )
        } else {
            (
                round_i32(b.start.y),
                round_i32(b.start.x),
                round_i32(b.end.x),
            )
        };
        for z in zones {
            let (left, top, right, bottom) = int_edges(z);
            let (edge, zlo, zhi) = match b.side {
                Edge::Left => (left, top, bottom),
                Edge::Right => (right, top, bottom),
                Edge::Top => (top, left, right),
                Edge::Bottom => (bottom, left, right),
            };
            let (from, to) = (lo.max(zlo), hi.min(zhi));
            if edge != line || to <= from {
                continue;
            }
            out.push(if vertical {
                (line, from, line, to - 1)
            } else {
                (from, line, to - 1, line)
            });
        }
    }
    out
}

/// Where to send an absolute motion for a warp to `to`.
///
/// `KWin` exposes one absolute device with one region per output, in global logical coordinates
/// (= device-local coordinates). Picks the region containing `to`, else the nearest one, and
/// clamps `to` into it (libei drops points outside every region). `None` without regions.
pub(crate) fn warp_target(regions: &[Rect], to: Point) -> Option<Point> {
    if let Some(r) = regions.iter().find(|r| r.contains(to)) {
        return Some(r.clamp(to));
    }
    regions
        .iter()
        .map(|r| r.clamp(to))
        .min_by(|a, b| dist2(*a, to).total_cmp(&dist2(*b, to)))
}

/// Squared distance.
fn dist2(a: Point, b: Point) -> f64 {
    (a.x - b.x).powi(2) + (a.y - b.y).powi(2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn barrier(side: Edge, start: (f64, f64), end: (f64, f64)) -> Barrier {
        Barrier {
            id: 1,
            side,
            start: Point::new(start.0, start.1),
            end: Point::new(end.0, end.1),
        }
    }

    const FHD: Rect = Rect::new(0.0, 0.0, 1920.0, 1080.0);

    #[test]
    fn buttons_round_trip() {
        for b in [
            Button::Left,
            Button::Right,
            Button::Middle,
            Button::Back,
            Button::Forward,
            Button::Other(0x115),
        ] {
            assert_eq!(button_from_evdev(button_to_evdev(b)), b);
        }
        assert_eq!(button_to_evdev(Button::Left), 0x110);
        assert_eq!(button_from_evdev(0x113), Button::Back);
    }

    #[test]
    fn right_edge_full_height() {
        let b = barrier(Edge::Right, (1920.0, 0.0), (1920.0, 1080.0));
        assert_eq!(portal_barriers(&[b], &[FHD]), vec![(1920, 0, 1920, 1079)]);
    }

    #[test]
    fn left_top_bottom_edges() {
        let z = Rect::new(100.0, 50.0, 800.0, 600.0);
        let left = barrier(Edge::Left, (100.0, 50.0), (100.0, 650.0));
        let top = barrier(Edge::Top, (100.0, 50.0), (900.0, 50.0));
        let bottom = barrier(Edge::Bottom, (200.0, 650.0), (300.0, 650.0));
        assert_eq!(
            portal_barriers(&[left, top, bottom], &[z]),
            vec![
                (100, 50, 100, 649),
                (100, 50, 899, 50),
                (200, 650, 299, 650)
            ]
        );
    }

    #[test]
    fn partial_segment_is_rounded() {
        // A neighbour offset by a fractional amount: 299.6..1080 rounds to 300..1080.
        let b = barrier(Edge::Right, (1919.8, 299.6), (1920.2, 1080.0));
        assert_eq!(portal_barriers(&[b], &[FHD]), vec![(1920, 300, 1920, 1079)]);
    }

    #[test]
    fn segment_is_clipped_to_the_zone() {
        let b = barrier(Edge::Right, (1920.0, -500.0), (1920.0, 5000.0));
        assert_eq!(portal_barriers(&[b], &[FHD]), vec![(1920, 0, 1920, 1079)]);
    }

    #[test]
    fn barrier_off_every_zone_edge_is_dropped() {
        let b = barrier(Edge::Right, (1000.0, 0.0), (1000.0, 1080.0));
        assert_eq!(portal_barriers(&[b], &[FHD]), vec![]);
        // On the edge line but entirely outside the zone's extent.
        let b = barrier(Edge::Right, (1920.0, 2000.0), (1920.0, 3000.0));
        assert_eq!(portal_barriers(&[b], &[FHD]), vec![]);
    }

    #[test]
    fn multi_monitor_picks_the_matching_zone() {
        // Two monitors side by side, the right one taller and offset upwards.
        let left = FHD;
        let right = Rect::new(1920.0, -200.0, 2560.0, 1440.0);
        let zones = [left, right];
        // Right edge of the right monitor.
        let r = barrier(Edge::Right, (4480.0, -200.0), (4480.0, 1240.0));
        // Top edge of the left monitor, and bottom of the right one.
        let t = barrier(Edge::Top, (0.0, 0.0), (1920.0, 0.0));
        let bo = barrier(Edge::Bottom, (1920.0, 1240.0), (4480.0, 1240.0));
        assert_eq!(
            portal_barriers(&[r, t, bo], &zones),
            vec![
                (4480, -200, 4480, 1239),
                (0, 0, 1919, 0),
                (1920, 1240, 4479, 1240)
            ]
        );
    }

    #[test]
    fn segment_spanning_two_zones_splits() {
        // Two monitors stacked with the same left edge; one barrier covering both.
        let zones = [FHD, Rect::new(0.0, 1080.0, 1920.0, 1080.0)];
        let b = barrier(Edge::Left, (0.0, 0.0), (0.0, 2160.0));
        assert_eq!(
            portal_barriers(&[b], &zones),
            vec![(0, 0, 0, 1079), (0, 1080, 0, 2159)]
        );
    }

    #[test]
    fn discrete_scroll_wins_over_smooth_in_a_frame() {
        let mut acc = ScrollAccumulator::default();
        acc.smooth(0.0, 15.0);
        acc.discrete(0, 120);
        assert_eq!(acc.frame(), vec![(Axis::Vertical, 120)]);
        assert_eq!(acc.frame(), vec![]);
    }

    #[test]
    fn smooth_scroll_converts_and_carries_remainder() {
        let mut acc = ScrollAccumulator::default();
        acc.smooth(-15.0, 7.5);
        assert_eq!(
            acc.frame(),
            vec![(Axis::Horizontal, -120), (Axis::Vertical, 60)]
        );
        // 0.1 px = 0.8 units rounds to 1; the -0.2 remainder carries into the next frames.
        acc.smooth(0.0, 0.1);
        assert_eq!(acc.frame(), vec![(Axis::Vertical, 1)]);
        acc.smooth(0.0, 0.1);
        assert_eq!(acc.frame(), vec![(Axis::Vertical, 1)]);
        acc.smooth(0.0, 0.01);
        assert_eq!(acc.frame(), vec![]);
    }

    #[test]
    fn warp_picks_containing_region() {
        let regions = [FHD, Rect::new(1920.0, 0.0, 2560.0, 1440.0)];
        assert_eq!(
            warp_target(&regions, Point::new(3000.0, 1200.0)),
            Some(Point::new(3000.0, 1200.0))
        );
        assert_eq!(
            warp_target(&regions, Point::new(10.0, 20.0)),
            Some(Point::new(10.0, 20.0))
        );
    }

    #[test]
    fn warp_outside_clamps_to_nearest_region() {
        let regions = [FHD, Rect::new(1920.0, 0.0, 2560.0, 1440.0)];
        // Below the shorter left monitor, nearer to it than to the right one.
        assert_eq!(
            warp_target(&regions, Point::new(100.0, 1300.0)),
            Some(Point::new(100.0, 1079.0))
        );
        assert_eq!(warp_target(&[], Point::new(0.0, 0.0)), None);
    }
}
