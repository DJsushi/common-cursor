//! A scripted [`Platform`] for tests: capture events are pushed by the test, injected input
//! and capture calls are recorded.

use std::sync::{Arc, Mutex, MutexGuard};

use async_trait::async_trait;
use cc_core::layout::Barrier;
use cc_core::platform::{Capture, CaptureEvent, Inject, Platform};
use cc_core::{InputEvent, Point, Rect};
use tokio::sync::{mpsc, watch};

/// What the fake platform saw.
#[derive(Clone, Debug, Default)]
pub struct FakeLog {
    /// Injected events, in order.
    pub injected: Vec<InputEvent>,
    /// Warp targets, in order.
    pub warps: Vec<Point>,
    /// `Capture::release` calls, in order.
    pub releases: Vec<Option<Point>>,
    /// Currently armed barriers.
    pub barriers: Vec<Barrier>,
}

/// Test side of a [`FakePlatform`].
#[derive(Clone, Debug)]
pub struct FakeControl {
    /// Push capture events (as if the local user moved the mouse).
    pub capture: mpsc::UnboundedSender<CaptureEvent>,
    /// The record.
    log: Arc<Mutex<FakeLog>>,
    /// `false` holds `Platform::inject` (as if a permission dialog were open).
    inject_open: Arc<watch::Sender<bool>>,
}

impl FakeControl {
    /// Hold (`false`) or let through (`true`) creating the injector.
    pub fn set_inject_open(&self, open: bool) {
        self.inject_open.send_replace(open);
    }

    /// A snapshot of the record.
    #[must_use]
    pub fn log(&self) -> FakeLog {
        lock(&self.log).clone()
    }
}

/// A [`Platform`] with fixed monitors and scripted capture.
#[derive(Debug)]
pub struct FakePlatform {
    /// Reported monitors.
    monitors: Vec<Rect>,
    /// Capture events, taken by the first `capture()`.
    events: Mutex<Option<mpsc::UnboundedReceiver<CaptureEvent>>>,
    /// `Platform::inject` waits until this is `true`.
    inject_open: Arc<watch::Sender<bool>>,
    /// The record.
    log: Arc<Mutex<FakeLog>>,
}

impl FakePlatform {
    /// A fake platform with these monitors, and its control handle.
    #[must_use]
    pub fn new(monitors: Vec<Rect>) -> (Self, FakeControl) {
        let (tx, rx) = mpsc::unbounded_channel();
        let log = Arc::new(Mutex::new(FakeLog::default()));
        let inject_open = Arc::new(watch::channel(true).0);
        (
            Self {
                monitors,
                events: Mutex::new(Some(rx)),
                inject_open: Arc::clone(&inject_open),
                log: Arc::clone(&log),
            },
            FakeControl {
                capture: tx,
                log,
                inject_open,
            },
        )
    }
}

/// Lock, ignoring poisoning (a test panicked elsewhere).
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[async_trait]
impl Platform for FakePlatform {
    fn name(&self) -> &'static str {
        "fake"
    }

    async fn monitors(&self) -> anyhow::Result<Vec<Rect>> {
        Ok(self.monitors.clone())
    }

    async fn capture(&self) -> anyhow::Result<Box<dyn Capture>> {
        let rx = lock(&self.events)
            .take()
            .ok_or_else(|| anyhow::anyhow!("capture already taken"))?;
        Ok(Box::new(FakeCapture {
            rx,
            log: Arc::clone(&self.log),
        }))
    }

    async fn inject(&self) -> anyhow::Result<Box<dyn Inject>> {
        self.inject_open.subscribe().wait_for(|open| *open).await?;
        Ok(Box::new(FakeInject {
            log: Arc::clone(&self.log),
        }))
    }
}

/// Scripted capture.
struct FakeCapture {
    /// Events from the test.
    rx: mpsc::UnboundedReceiver<CaptureEvent>,
    /// The record.
    log: Arc<Mutex<FakeLog>>,
}

#[async_trait]
impl Capture for FakeCapture {
    async fn set_barriers(&mut self, barriers: &[Barrier]) -> anyhow::Result<()> {
        lock(&self.log).barriers = barriers.to_vec();
        Ok(())
    }

    async fn next(&mut self) -> anyhow::Result<CaptureEvent> {
        match self.rx.recv().await {
            Some(ev) => Ok(ev),
            // The test dropped its handle: never produce anything again.
            None => std::future::pending().await,
        }
    }

    async fn release(&mut self, at: Option<Point>) -> anyhow::Result<()> {
        lock(&self.log).releases.push(at);
        Ok(())
    }
}

/// Recording injector.
struct FakeInject {
    /// The record.
    log: Arc<Mutex<FakeLog>>,
}

#[async_trait]
impl Inject for FakeInject {
    async fn inject(&mut self, ev: InputEvent) -> anyhow::Result<()> {
        lock(&self.log).injected.push(ev);
        Ok(())
    }

    async fn warp(&mut self, to: Point) -> anyhow::Result<()> {
        lock(&self.log).warps.push(to);
        Ok(())
    }
}
