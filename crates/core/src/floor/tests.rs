//! Floor tests: one or more per rule in PLAN.md §6.
//!
//! Canvas: A = `dev(1)` at x 0, B = `dev(2)` (this receiver) at x 1920, C = `dev(3)` at x 3840,
//! all 1920×1080.

use super::*;
use crate::layout::DeviceScreens;
use crate::{Axis, Rect};

/// Handoff idle time used by the tests.
const IDLE: Duration = Duration::from_millis(300);

/// Test device with all bytes `n`.
fn dev(n: u8) -> DeviceId {
    DeviceId([n; 32])
}

/// Device A.
const fn a() -> DeviceId {
    DeviceId([1; 32])
}

/// Device C.
const fn c() -> DeviceId {
    DeviceId([3; 32])
}

/// Three side-by-side full-HD devices.
fn canvas() -> Layout {
    let fhd = Rect::new(0.0, 0.0, 1920.0, 1080.0);
    Layout {
        version: 1,
        devices: (1..=3)
            .map(|i| DeviceScreens {
                device: dev(i),
                origin: Point::new(1920.0 * f64::from(i - 1), 0.0),
                monitors: vec![fhd],
            })
            .collect(),
    }
}

/// Floor of B.
fn floor() -> Floor {
    Floor::new(dev(2), canvas(), IDLE)
}

/// Ghost of device `n` (name "dev<n>", color `[n; 3]`).
fn ghost(n: u8, x: f64, y: f64) -> Ghost {
    Ghost {
        id: dev(n),
        name: format!("dev{n}"),
        color: [n; 3],
        at: Point::new(x, y),
    }
}

/// Enter device `n` at `(x, y)` with the naming of [`ghost`].
fn enter(f: &mut Floor, n: u8, x: f64, y: f64, now: Instant) -> Vec<Action> {
    f.enter(dev(n), format!("dev{n}"), [n; 3], Point::new(x, y), now)
}

/// Key event.
fn key(code: u32, pressed: bool) -> InputEvent {
    InputEvent::Key { code, pressed }
}

/// Left button event.
fn left(pressed: bool) -> InputEvent {
    InputEvent::Button {
        button: Button::Left,
        pressed,
    }
}

/// Motion event.
fn motion(dx: f64, dy: f64) -> InputEvent {
    InputEvent::Motion { dx, dy }
}

/// A enters at (100, 100) and takes the floor with a key press of `KEY_A` (30) and release.
fn with_owner_a(t0: Instant) -> Floor {
    let mut f = floor();
    enter(&mut f, 1, 100.0, 100.0, t0);
    f.input(a(), key(30, true), t0);
    f.input(a(), key(30, false), t0);
    f
}

#[test]
fn rule1_enter_clamps_and_does_not_take_floor() {
    let t0 = Instant::now();
    let mut f = floor();
    assert_eq!(
        enter(&mut f, 1, -1.0, 2000.0, t0),
        vec![Action::Ghosts(vec![ghost(1, 0.0, 1079.0)])]
    );
    assert!(!f.has_owner());
}

#[test]
fn rule2_motion_is_clamped_into_monitors() {
    let t0 = Instant::now();
    let mut f = with_owner_a(t0);
    enter(&mut f, 3, 500.0, 500.0, t0);
    // C is a ghost (A is not idle): motion moves it, clamped at the bottom edge.
    assert_eq!(
        f.input(c(), motion(10.0, 5000.0), t0),
        vec![Action::Ghosts(vec![ghost(3, 510.0, 1079.0)])]
    );
}

#[test]
fn rule2_clamps_to_nearest_monitor_in_a_gap() {
    let t0 = Instant::now();
    let me = dev(2);
    let layout = Layout {
        version: 1,
        devices: vec![DeviceScreens {
            device: me,
            origin: Point::new(0.0, 0.0),
            monitors: vec![
                Rect::new(0.0, 0.0, 1920.0, 1080.0),
                Rect::new(1920.0, 0.0, 1280.0, 720.0),
            ],
        }],
    };
    let mut f = Floor::new(me, layout, IDLE);
    let out = f.enter(
        dev(1),
        "dev1".into(),
        [1; 3],
        Point::new(2500.0, 1000.0),
        t0,
    );
    // Gap below the second monitor: (2500, 719) is closer than (1919, 1000).
    assert_eq!(out, vec![Action::Ghosts(vec![ghost(1, 2500.0, 719.0)])]);
}

#[test]
fn rule3_first_input_takes_floor() {
    let t0 = Instant::now();
    let mut f = floor();
    enter(&mut f, 1, 100.0, 100.0, t0);
    assert_eq!(
        f.input(a(), key(30, true), t0),
        vec![
            Action::Warp(Point::new(100.0, 100.0)),
            Action::SendFloor {
                to: a(),
                owner: true
            },
            Action::Inject(key(30, true)),
            Action::Ghosts(vec![]),
        ]
    );
    assert!(f.has_owner());
}

#[test]
fn rule3_motion_takes_floor_by_warping_to_new_position() {
    let t0 = Instant::now();
    let mut f = floor();
    enter(&mut f, 1, 100.0, 100.0, t0);
    assert_eq!(
        f.input(a(), motion(5.0, -3.0), t0),
        vec![
            Action::Warp(Point::new(105.0, 97.0)),
            Action::SendFloor {
                to: a(),
                owner: true
            },
            Action::Ghosts(vec![]),
        ]
    );
}

#[test]
fn rule4_owner_input_is_injected() {
    let t0 = Instant::now();
    let mut f = with_owner_a(t0);
    for ev in [
        motion(1.0, 1.0),
        left(true),
        left(false),
        InputEvent::Scroll {
            axis: Axis::Vertical,
            value120: 120,
        },
    ] {
        assert_eq!(f.input(a(), ev, t0), vec![Action::Inject(ev)]);
    }
}

#[test]
fn rule5_idle_owner_hands_off() {
    let t0 = Instant::now();
    let mut f = with_owner_a(t0);
    enter(&mut f, 3, 500.0, 500.0, t0);
    let later = t0 + IDLE;
    assert_eq!(
        f.input(c(), key(31, true), later),
        vec![
            Action::SendFloor {
                to: a(),
                owner: false
            },
            Action::SendFloor {
                to: c(),
                owner: true
            },
            Action::Warp(Point::new(500.0, 500.0)),
            Action::Inject(key(31, true)),
            Action::Ghosts(vec![ghost(1, 100.0, 100.0)]),
        ]
    );
}

#[test]
fn rule5_busy_owner_keeps_floor_and_ghost_input_is_dropped() {
    let t0 = Instant::now();
    let mut f = with_owner_a(t0);
    enter(&mut f, 3, 500.0, 500.0, t0);
    let soon = t0 + IDLE / 2;
    assert_eq!(f.input(c(), key(31, true), soon), vec![]);
    assert_eq!(f.input(c(), left(true), soon), vec![]);
    // Later C takes over; its release of the dropped press is an orphan (rule 6).
    let later = soon + IDLE;
    assert_eq!(f.input(c(), key(31, false), later), vec![]);
    assert_eq!(f.input(c(), left(false), later), vec![]);
    let out = f.input(c(), key(32, true), later);
    assert!(out.contains(&Action::SendFloor {
        to: c(),
        owner: true
    }));
}

#[test]
fn rule5_held_key_blocks_handoff() {
    let t0 = Instant::now();
    let mut f = with_owner_a(t0);
    f.input(a(), key(42, true), t0);
    enter(&mut f, 3, 500.0, 500.0, t0);
    let later = t0 + IDLE * 10;
    assert_eq!(f.input(c(), key(31, true), later), vec![]);
    assert_eq!(
        f.input(c(), motion(1.0, 0.0), later),
        vec![Action::Ghosts(vec![ghost(3, 501.0, 500.0)])]
    );
    // A releases: injected, and A is busy again, so C still waits.
    assert_eq!(
        f.input(a(), key(42, false), later),
        vec![Action::Inject(key(42, false))]
    );
}

#[test]
fn rule5_held_button_blocks_handoff() {
    let t0 = Instant::now();
    let mut f = with_owner_a(t0);
    f.input(a(), left(true), t0);
    enter(&mut f, 3, 500.0, 500.0, t0);
    assert_eq!(f.input(c(), key(31, true), t0 + IDLE * 10), vec![]);
    assert!(f.has_owner());
}

#[test]
fn rule6_orphan_release_is_dropped() {
    let t0 = Instant::now();
    let mut f = with_owner_a(t0);
    assert_eq!(f.input(a(), key(99, false), t0), vec![]);
    assert_eq!(f.input(a(), left(false), t0), vec![]);
    // And it never takes a free floor.
    let mut free = floor();
    enter(&mut free, 1, 0.0, 0.0, t0);
    assert_eq!(free.input(a(), key(30, false), t0), vec![]);
    assert!(!free.has_owner());
}

#[test]
fn rule7_exit_onto_third_device() {
    let t0 = Instant::now();
    let mut f = floor();
    enter(&mut f, 1, 1900.0, 500.0, t0);
    f.input(a(), key(42, true), t0);
    f.input(a(), left(true), t0);
    // Unclamped x = 1950 is past B's right barrier; crossing moves 1 px further:
    // local 1951 → canvas 1920 + 1951.
    assert_eq!(
        f.input(a(), motion(50.0, 0.0), t0),
        vec![
            Action::SendLeave {
                to: a(),
                canvas: Point::new(3871.0, 500.0)
            },
            Action::Inject(key(42, false)),
            Action::Inject(left(false)),
        ]
    );
    assert!(!f.has_owner());
    // A is gone: its input is ignored.
    assert_eq!(f.input(a(), key(42, false), t0), vec![]);
}

#[test]
fn rule7_ghost_exit_and_slow_motion_past_last_pixel() {
    let t0 = Instant::now();
    let mut f = with_owner_a(t0);
    enter(&mut f, 3, 1919.0, 10.0, t0);
    // Half a pixel past the last pixel still crosses (to C, on the right).
    assert_eq!(
        f.input(c(), motion(0.5, 0.0), t0),
        vec![
            Action::SendLeave {
                to: c(),
                canvas: Point::new(3841.0, 10.0)
            },
            Action::Ghosts(vec![]),
        ]
    );
    assert!(f.has_owner());
}

#[test]
fn rule7_no_neighbour_means_clamp() {
    let t0 = Instant::now();
    let mut f = with_owner_a(t0);
    // Top edge has no neighbour.
    assert_eq!(
        f.input(a(), motion(0.0, -500.0), t0),
        vec![Action::Inject(motion(0.0, -500.0))]
    );
    enter(&mut f, 3, 50.0, 50.0, t0);
    f.input(c(), motion(0.0, -500.0), t0);
    assert_eq!(
        f.input(c(), motion(1.0, 0.0), t0),
        vec![Action::Ghosts(vec![ghost(3, 51.0, 0.0)])]
    );
}

#[test]
fn rule8_disconnect_releases_without_leave() {
    let t0 = Instant::now();
    let mut f = with_owner_a(t0);
    f.input(a(), key(42, true), t0);
    enter(&mut f, 3, 500.0, 500.0, t0);
    assert_eq!(f.disconnect(a()), vec![Action::Inject(key(42, false))]);
    assert!(!f.has_owner());
    assert_eq!(f.disconnect(c()), vec![Action::Ghosts(vec![])]);
    assert_eq!(f.disconnect(c()), vec![]);
}

#[test]
fn rule9_ghosts_exclude_owner_and_only_change_on_change() {
    let t0 = Instant::now();
    let mut f = with_owner_a(t0);
    // Owner motion: no ghost update.
    assert_eq!(
        f.input(a(), motion(3.0, 0.0), t0),
        vec![Action::Inject(motion(3.0, 0.0))]
    );
    assert_eq!(
        enter(&mut f, 3, 7.0, 8.0, t0),
        vec![Action::Ghosts(vec![ghost(3, 7.0, 8.0)])]
    );
    // Ghost scroll changes nothing visible.
    let scroll = InputEvent::Scroll {
        axis: Axis::Horizontal,
        value120: -120,
    };
    assert_eq!(f.input(c(), scroll, t0), vec![]);
    // Ghost motion into a clamp that does not move it: no update.
    assert_eq!(f.input(c(), motion(0.0, -100.0), t0).len(), 1);
    assert_eq!(f.input(c(), motion(0.0, -100.0), t0), vec![]);
}

#[test]
fn unknown_sender_is_ignored() {
    let mut f = floor();
    assert_eq!(f.input(dev(7), key(1, true), Instant::now()), vec![]);
    assert!(!f.has_owner());
}
