//! Points, rectangles and edges in logical pixels.

use serde::{Deserialize, Serialize};

/// A position in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Point {
    /// Horizontal coordinate, growing to the right.
    pub x: f64,
    /// Vertical coordinate, growing downwards.
    pub y: f64,
}

impl Point {
    /// Creates a point.
    #[must_use]
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

/// Logical pixels.
///
/// Containment is half-open: a rect covers `x..x + w` and `y..y + h`, so two rects that share an
/// edge do not overlap.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Rect {
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width.
    pub w: f64,
    /// Height.
    pub h: f64,
}

impl Rect {
    /// Creates a rect.
    #[must_use]
    pub const fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }

    /// Right edge (exclusive).
    #[must_use]
    pub fn right(&self) -> f64 {
        self.x + self.w
    }

    /// Bottom edge (exclusive).
    #[must_use]
    pub fn bottom(&self) -> f64 {
        self.y + self.h
    }

    /// Whether `p` lies inside (half-open).
    #[must_use]
    pub fn contains(&self, p: Point) -> bool {
        p.x >= self.x && p.x < self.right() && p.y >= self.y && p.y < self.bottom()
    }

    /// Whether the two rects share a region of positive area.
    #[must_use]
    pub fn overlaps(&self, other: &Rect) -> bool {
        self.x < other.right()
            && other.x < self.right()
            && self.y < other.bottom()
            && other.y < self.bottom()
    }

    /// The same rect moved by `by`.
    #[must_use]
    pub fn offset(&self, by: Point) -> Rect {
        Rect::new(self.x + by.x, self.y + by.y, self.w, self.h)
    }

    /// All four numbers are finite.
    #[must_use]
    pub fn is_finite(&self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.w.is_finite() && self.h.is_finite()
    }

    /// Nearest point to `p` on the pixel grid of this rect: `x..=right - 1`, `y..=bottom - 1`.
    ///
    /// The last pixel, not the exclusive edge, is the limit, so a cursor clamped here is still
    /// inside the rect.
    #[must_use]
    pub fn clamp(&self, p: Point) -> Point {
        Point::new(
            p.x.clamp(self.x, (self.right() - 1.0).max(self.x)),
            p.y.clamp(self.y, (self.bottom() - 1.0).max(self.y)),
        )
    }
}

/// A side of a rectangle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Edge {
    /// Smallest x.
    Left,
    /// Largest x.
    Right,
    /// Smallest y.
    Top,
    /// Largest y.
    Bottom,
}

impl Edge {
    /// Unit vector pointing out of a rect through this edge.
    #[must_use]
    pub const fn outward(self) -> Point {
        match self {
            Edge::Left => Point::new(-1.0, 0.0),
            Edge::Right => Point::new(1.0, 0.0),
            Edge::Top => Point::new(0.0, -1.0),
            Edge::Bottom => Point::new(0.0, 1.0),
        }
    }
}
