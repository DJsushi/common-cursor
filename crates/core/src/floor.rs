//! Floor control on a receiver: which sender drives the real cursor and keyboard.
//!
//! Several senders can be on one receiver at once. Exactly one of them (the *owner*) has its
//! input injected; the others are drawn as [`Ghost`]s. The floor passes on after the owner has
//! been idle for `handoff_idle` while holding nothing, so a key or button is never left stuck.
//!
//! [`Floor`] is a pure state machine: it takes events and a `now: Instant`, and returns
//! [`Action`]s for the daemon to carry out. Rules (PLAN.md §6):
//!
//! 1. `enter` places the sender at `at`, clamped into this device's monitors. Entering does not
//!    take the floor.
//! 2. `Motion` always moves the sender's virtual position, clamped into the union of monitors
//!    (nearest monitor when in a gap).
//! 3. Input from S with no owner → S becomes owner: `Warp(S.pos)`, `SendFloor{S,true}`, then
//!    inject. A `Motion` that takes the floor is not injected: the warp already goes to the
//!    position after the motion.
//! 4. Input from the owner → inject; update held sets.
//! 5. Input from S while O owns: O idle ≥ `handoff_idle` **and** O holds nothing → handoff
//!    (`SendFloor{O,false}`, `SendFloor{S,true}`, `Warp(S.pos)`, inject); otherwise S is a ghost:
//!    motion moves the ghost only; keys/buttons/scroll are dropped and not recorded as held.
//! 6. A release for something the sender does not hold as injected is dropped (and never takes
//!    the floor).
//! 7. Exit: when a motion pushes S's unclamped position across one of this device's barriers and
//!    the crossing rule lands on a device → `SendLeave{S, canvas point}`, remove S; if S was
//!    owner, inject releases for everything S holds and clear the owner.
//! 8. `disconnect` = exit without `SendLeave`.
//! 9. `Ghosts` lists every present sender except the owner; emitted whenever that list or a
//!    position changes.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use crate::{Button, DeviceId, Ghost, InputEvent, Point, Rect, layout::Layout};

#[cfg(test)]
mod tests;

/// Something the daemon must do, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Inject this event locally.
    Inject(InputEvent),
    /// Move the real cursor to this device-local position.
    Warp(Point),
    /// Tell sender `to` that its cursor left this device at `canvas`.
    SendLeave {
        /// The sender.
        to: DeviceId,
        /// Canvas point where the cursor continues.
        canvas: Point,
    },
    /// Tell sender `to` whether it now owns the floor.
    SendFloor {
        /// The sender.
        to: DeviceId,
        /// `true` = it owns the floor now.
        owner: bool,
    },
    /// New ghost list for the overlay.
    Ghosts(Vec<Ghost>),
}

/// One sender present on this device.
#[derive(Clone, Debug)]
struct Sender {
    /// Label for its ghost.
    name: String,
    /// Color for its ghost.
    color: [u8; 3],
    /// Virtual cursor position, device-local, always clamped into the monitors.
    pos: Point,
    /// Keys injected as pressed and not yet released.
    keys: BTreeSet<u32>,
    /// Buttons injected as pressed and not yet released.
    buttons: Vec<Button>,
    /// Time of the last input event.
    last_input: Instant,
}

impl Sender {
    /// Holds no injected key or button.
    fn holds_nothing(&self) -> bool {
        self.keys.is_empty() && self.buttons.is_empty()
    }

    /// Whether `ev` releases something this sender does not hold as injected.
    fn is_orphan_release(&self, ev: InputEvent) -> bool {
        match ev {
            InputEvent::Key {
                code,
                pressed: false,
            } => !self.keys.contains(&code),
            InputEvent::Button {
                button,
                pressed: false,
            } => !self.buttons.contains(&button),
            _ => false,
        }
    }

    /// Record `ev` in the held sets and emit it.
    fn inject(&mut self, ev: InputEvent, out: &mut Vec<Action>) {
        match ev {
            InputEvent::Key { code, pressed } => {
                if pressed {
                    self.keys.insert(code);
                } else {
                    self.keys.remove(&code);
                }
            }
            InputEvent::Button { button, pressed } => {
                self.buttons.retain(|b| *b != button);
                if pressed {
                    self.buttons.push(button);
                }
            }
            InputEvent::Motion { .. } | InputEvent::Scroll { .. } => {}
        }
        out.push(Action::Inject(ev));
    }

    /// Release actions for everything held: keys (ascending), then buttons (press order).
    fn releases(&self) -> impl Iterator<Item = Action> + '_ {
        let keys = self.keys.iter().map(|&code| InputEvent::Key {
            code,
            pressed: false,
        });
        let buttons = self.buttons.iter().map(|&button| InputEvent::Button {
            button,
            pressed: false,
        });
        keys.chain(buttons).map(Action::Inject)
    }
}

/// Floor state of one receiver.
#[derive(Debug)]
pub struct Floor {
    /// This device.
    me: DeviceId,
    /// Current session layout.
    layout: Layout,
    /// Owner idle time after which another sender may take over.
    handoff_idle: Duration,
    /// Present senders, ordered by id so ghost lists are deterministic.
    senders: BTreeMap<DeviceId, Sender>,
    /// Current floor owner, always a key of `senders`.
    owner: Option<DeviceId>,
    /// Ghost list last emitted.
    ghosts: Vec<Ghost>,
}

impl Floor {
    /// A floor for device `me` with no senders.
    #[must_use]
    pub fn new(me: DeviceId, layout: Layout, handoff_idle: Duration) -> Self {
        Self {
            me,
            layout,
            handoff_idle,
            senders: BTreeMap::new(),
            owner: None,
            ghosts: Vec::new(),
        }
    }

    /// Replace the layout. Positions are re-clamped silently; the next event reports them.
    pub fn set_layout(&mut self, layout: Layout) {
        self.layout = layout;
        let monitors = self.monitors().to_vec();
        for s in self.senders.values_mut() {
            s.pos = clamp(&monitors, s.pos);
        }
    }

    /// Sender `from` arrived at `at` (device-local). Rule 1.
    pub fn enter(
        &mut self,
        from: DeviceId,
        name: String,
        color: [u8; 3],
        at: Point,
        now: Instant,
    ) -> Vec<Action> {
        let pos = clamp(self.monitors(), at);
        let mut out = Vec::new();
        if let Some(s) = self.senders.get_mut(&from) {
            s.name = name;
            s.color = color;
            s.pos = pos;
            if self.owner == Some(from) {
                out.push(Action::Warp(pos));
            }
        } else {
            self.senders.insert(
                from,
                Sender {
                    name,
                    color,
                    pos,
                    keys: BTreeSet::new(),
                    buttons: Vec::new(),
                    last_input: now,
                },
            );
        }
        self.emit_ghosts(&mut out);
        out
    }

    /// Input event from sender `from`. Rules 2–7. Senders that never entered are ignored.
    pub fn input(&mut self, from: DeviceId, ev: InputEvent, now: Instant) -> Vec<Action> {
        let monitors = self.monitors().to_vec();
        let mut out = Vec::new();
        let Some(s) = self.senders.get_mut(&from) else {
            return out;
        };
        s.last_input = now;
        if let InputEvent::Motion { dx, dy } = ev {
            let raw = Point::new(s.pos.x + dx, s.pos.y + dy);
            if !monitors.iter().any(|m| on_pixels(m, raw))
                && let Some((_, canvas)) = self.layout.crossing(self.me, raw)
            {
                return self.exit(from, Some(canvas));
            }
            s.pos = clamp(&monitors, raw);
        } else if s.is_orphan_release(ev) {
            return out;
        }

        let takes_floor = match self.owner {
            None => true,
            Some(o) if o == from => false,
            Some(o) => {
                let owner = &self.senders[&o];
                if now.saturating_duration_since(owner.last_input) >= self.handoff_idle
                    && owner.holds_nothing()
                {
                    out.push(Action::SendFloor {
                        to: o,
                        owner: false,
                    });
                    true
                } else {
                    // Ghost: motion already moved it; everything else is dropped.
                    self.emit_ghosts(&mut out);
                    return out;
                }
            }
        };

        let Some(s) = self.senders.get_mut(&from) else {
            return out;
        };
        if takes_floor {
            self.owner = Some(from);
            if out.is_empty() {
                // No previous owner: rule 3 order.
                out.push(Action::Warp(s.pos));
                out.push(Action::SendFloor {
                    to: from,
                    owner: true,
                });
            } else {
                // Handoff: rule 5 order.
                out.push(Action::SendFloor {
                    to: from,
                    owner: true,
                });
                out.push(Action::Warp(s.pos));
            }
            if !matches!(ev, InputEvent::Motion { .. }) {
                s.inject(ev, &mut out);
            }
        } else {
            s.inject(ev, &mut out);
        }
        self.emit_ghosts(&mut out);
        out
    }

    /// Sender `from` is gone (connection lost or denied). Rule 8.
    pub fn disconnect(&mut self, from: DeviceId) -> Vec<Action> {
        self.exit(from, None)
    }

    /// Whether some sender owns the floor.
    #[must_use]
    pub fn has_owner(&self) -> bool {
        self.owner.is_some()
    }

    /// Remove `from`; send `Leave` if `canvas` is given; release what it held if it owned the
    /// floor. Rules 7 and 8.
    fn exit(&mut self, from: DeviceId, canvas: Option<Point>) -> Vec<Action> {
        let mut out = Vec::new();
        let Some(s) = self.senders.remove(&from) else {
            return out;
        };
        if let Some(canvas) = canvas {
            out.push(Action::SendLeave { to: from, canvas });
        }
        if self.owner == Some(from) {
            out.extend(s.releases());
            self.owner = None;
        }
        self.emit_ghosts(&mut out);
        out
    }

    /// This device's monitors (empty if it is not on the canvas yet).
    fn monitors(&self) -> &[Rect] {
        self.layout
            .screens(self.me)
            .map_or(&[], |d| d.monitors.as_slice())
    }

    /// Push `Ghosts` if the ghost list differs from the last one emitted. Rule 9.
    fn emit_ghosts(&mut self, out: &mut Vec<Action>) {
        let ghosts: Vec<Ghost> = self
            .senders
            .iter()
            .filter(|(id, _)| Some(**id) != self.owner)
            .map(|(&id, s)| Ghost {
                id,
                name: s.name.clone(),
                color: s.color,
                at: s.pos,
            })
            .collect();
        if ghosts != self.ghosts {
            self.ghosts.clone_from(&ghosts);
            out.push(Action::Ghosts(ghosts));
        }
    }
}

/// Whether `p` is on one of `m`'s pixels: `x..=right - 1`, `y..=bottom - 1`, the same range
/// [`Rect::clamp`] uses. Past the last pixel counts as outside so slow motion can still exit.
fn on_pixels(m: &Rect, p: Point) -> bool {
    p.x >= m.x && p.x <= m.right() - 1.0 && p.y >= m.y && p.y <= m.bottom() - 1.0
}

/// `p` clamped into the nearest monitor; unchanged when there are no monitors.
fn clamp(monitors: &[Rect], p: Point) -> Point {
    monitors
        .iter()
        .map(|m| m.clamp(p))
        .min_by(|a, b| dist2(*a, p).total_cmp(&dist2(*b, p)))
        .unwrap_or(p)
}

/// Squared distance.
fn dist2(a: Point, b: Point) -> f64 {
    (a.x - b.x).powi(2) + (a.y - b.y).powi(2)
}
