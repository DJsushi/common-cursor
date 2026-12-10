//! Manual check: animates three ghosts for 30 s on the current Wayland desktop.
//!
//! `cargo run -p cc-overlay --example demo [WIDTH HEIGHT]` — the size (default 1920x1080) is the
//! area, from the top-left of the desktop, the ghosts roam in. Clicks must go through to
//! the windows below, and the labels must stay readable on light and dark backgrounds.

use std::{f64::consts::TAU, sync::mpsc, thread, time::Duration};

use cc_core::{DeviceId, Point};
use cc_overlay::Ghost;

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1).map(|a| a.parse::<f64>());
    let w = args.next().transpose()?.unwrap_or(1920.0);
    let h = args.next().transpose()?.unwrap_or(1080.0);
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let who = [
            ("alice", [230, 60, 60]),
            ("bob", [60, 200, 90]),
            ("carol", [240, 220, 60]),
        ];
        for frame in 0..30 * 60 {
            let t = f64::from(frame) / 60.0;
            let ghosts = who
                .iter()
                .zip(1u8..)
                .map(|(&(name, color), n)| {
                    let phase = t * 0.3 * f64::from(n) + f64::from(n);
                    Ghost {
                        id: DeviceId([n; 32]),
                        name: name.into(),
                        color,
                        at: Point::new(
                            w / 2.0 + w * 0.4 * (phase * TAU).cos(),
                            h / 2.0 + h * 0.4 * (phase * TAU * 0.7).sin(),
                        ),
                    }
                })
                .collect();
            if tx.send(ghosts).is_err() {
                return;
            }
            thread::sleep(Duration::from_millis(16));
        }
    });
    cc_overlay::run(rx)
}
