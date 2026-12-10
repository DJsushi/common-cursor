//! Manual probe for the Wayland portal platform, on a real KDE Plasma session.
//!
//! ```text
//! cargo run -p cc-platform-wayland --example probe -- monitors
//! cargo run -p cc-platform-wayland --example probe -- capture
//! cargo run -p cc-platform-wayland --example probe -- inject
//! ```
//!
//! `capture` arms a barrier on the right edge of the right-most monitor and prints every capture
//! event; Left Ctrl + Left Shift + Left Alt + Left Meta releases the capture (the cursor goes back
//! to the barrier). Ctrl+C quits. `inject` moves the cursor in a square, warps it to the centre
//! of the first monitor and types `hello`. Set `RUST_LOG=debug` for backend logs.
#![allow(clippy::print_stdout)] // a CLI probe reports on stdout

use std::{collections::HashSet, time::Duration};

use anyhow::{Context as _, bail};
use cc_core::{
    Edge, InputEvent, Point, Rect,
    layout::Barrier,
    platform::{CaptureEvent, Platform},
};

/// evdev codes of the emergency release chord: Left Ctrl, Left Shift, Left Alt, Left Meta.
const CHORD: [u32; 4] = [29, 42, 56, 125];
/// evdev codes for `hello`.
const HELLO: [u32; 5] = [35, 18, 38, 38, 24];

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();
    let platform = cc_platform_wayland::detect().context("not a Wayland session")?;
    println!("platform: {}", platform.name());
    match std::env::args().nth(1).as_deref() {
        Some("monitors") => {
            for m in platform.monitors().await? {
                println!("{m:?}");
            }
        }
        Some("capture") => capture(&*platform).await?,
        Some("inject") => inject(&*platform).await?,
        _ => bail!("usage: probe monitors|capture|inject"),
    }
    Ok(())
}

/// Arms the right edge and prints capture events until Ctrl+C.
async fn capture(platform: &dyn Platform) -> anyhow::Result<()> {
    let monitors = platform.monitors().await?;
    let right = monitors
        .iter()
        .max_by(|a, b| a.right().total_cmp(&b.right()))
        .context("no monitors")?;
    let barrier = Barrier {
        id: 1,
        side: Edge::Right,
        start: Point::new(right.right(), right.y),
        end: Point::new(right.right(), right.bottom()),
    };
    let mut capture = platform.capture().await?;
    capture.set_barriers(&[barrier]).await?;
    println!("armed {barrier:?}; push the cursor against the right edge");
    let mut held = HashSet::new();
    loop {
        let ev = tokio::select! {
            ev = capture.next() => ev?,
            _ = tokio::signal::ctrl_c() => break,
        };
        println!("{ev:?}");
        if let CaptureEvent::Input(InputEvent::Key { code, pressed }) = ev {
            if pressed {
                held.insert(code);
            } else {
                held.remove(&code);
            }
            if CHORD.iter().all(|k| held.contains(k)) {
                held.clear();
                let at = Point::new(right.right() - 1.0, right.y + right.h / 2.0);
                capture.release(Some(at)).await?;
                println!("released at {at:?}");
            }
        }
    }
    capture.release(None).await?;
    Ok(())
}

/// Square motion, warp to centre, type `hello`.
async fn inject(platform: &dyn Platform) -> anyhow::Result<()> {
    let monitors = platform.monitors().await?;
    let first: Rect = *monitors.first().context("no monitors")?;
    let mut inject = platform.inject().await?;
    let tick = Duration::from_millis(5);
    for (dx, dy) in [(4.0, 0.0), (0.0, 4.0), (-4.0, 0.0), (0.0, -4.0)] {
        for _ in 0..50 {
            inject.inject(InputEvent::Motion { dx, dy }).await?;
            tokio::time::sleep(tick).await;
        }
    }
    let centre = Point::new(first.x + first.w / 2.0, first.y + first.h / 2.0);
    inject.warp(centre).await?;
    println!("warped to {centre:?}; typing hello in 1 s (focus a text field)");
    tokio::time::sleep(Duration::from_secs(1)).await;
    for code in HELLO {
        for pressed in [true, false] {
            inject.inject(InputEvent::Key { code, pressed }).await?;
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
    // Let the backend thread flush before the handle is dropped.
    tokio::time::sleep(Duration::from_millis(200)).await;
    Ok(())
}
