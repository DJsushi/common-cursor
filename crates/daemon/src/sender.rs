//! Sender side: local capture, the crossing rule, routing input to the current receiver, and
//! the emergency release chord.

use cc_core::platform::CaptureEvent;
use cc_core::{DeviceId, InputEvent, Point};
use cc_ipc::Event;
use cc_net::ALPN_INPUT;
use cc_net::link;
use cc_net::wire::{ToReceiver, ToSender};
use tracing::{info, warn};

use crate::actor::{Daemon, LinkTx, Msg, attach};

/// Left Ctrl, Left Shift, Left Alt, Left Meta (evdev): held together while capturing, they
/// release the capture immediately (PLAN.md §10).
pub const EMERGENCY_CHORD: [u32; 4] = [29, 42, 56, 125];

impl Daemon {
    /// A capture event.
    pub(crate) async fn on_capture(&mut self, ev: anyhow::Result<CaptureEvent>) {
        match ev {
            Err(e) => {
                warn!("capture failed, disabling it: {e:#}");
                self.capture = None;
                self.armed = None;
                self.target = None;
            }
            Ok(CaptureEvent::Activated { at }) => {
                let crossing = self
                    .session
                    .as_ref()
                    .filter(|s| s.joined)
                    .and_then(|s| s.layout.crossing(self.me, at));
                match crossing {
                    Some((_, canvas)) => self.cross_to(canvas).await,
                    None => self.release_capture(None).await,
                }
            }
            Ok(CaptureEvent::Input(ev)) => self.on_captured_input(ev).await,
            Ok(CaptureEvent::Deactivated) => {
                // The receiver drops us (and releases what we held) when the link closes.
                if let Some(t) = self.target.take() {
                    self.outgoing.remove(&t);
                }
                self.chord.clear();
            }
        }
    }

    /// Forward captured input, watching for the emergency chord.
    async fn on_captured_input(&mut self, ev: InputEvent) {
        let Some(t) = self.target else {
            return;
        };
        if let InputEvent::Key { code, pressed } = ev
            && EMERGENCY_CHORD.contains(&code)
        {
            if pressed {
                self.chord.insert(code);
            } else {
                self.chord.remove(&code);
            }
            if self.chord.len() == EMERGENCY_CHORD.len() {
                warn!("emergency release chord");
                // Closing the link makes the receiver release everything we held.
                self.outgoing.remove(&t);
                self.release_capture(None).await;
                return;
            }
        }
        if let Some(l) = self.outgoing.get(&t) {
            let _ = l.tx.send(ToReceiver::Input(ev));
        }
    }

    /// Our cursor continues at `canvas`: home (release capture there) or onto another device.
    async fn cross_to(&mut self, canvas: Point) {
        let resolved = self.session.as_ref().and_then(|s| s.layout.resolve(canvas));
        match resolved {
            Some((d, local)) if d == self.me => self.release_capture(Some(local)).await,
            Some((d, local)) => {
                if self.ensure_outgoing(d) {
                    info!(receiver = %d, ?local, "entering");
                    if let Some(l) = self.outgoing.get(&d) {
                        let _ = l.tx.send(ToReceiver::Enter { at: local });
                    }
                    self.target = Some(d);
                    self.chord.clear();
                } else {
                    self.release_capture(None).await;
                }
            }
            None => self.release_capture(None).await,
        }
    }

    /// Make sure an input link to `d` exists (dialing it if needed); `false` if we do not know
    /// how to reach it.
    fn ensure_outgoing(&mut self, d: DeviceId) -> bool {
        if self.outgoing.contains_key(&d) {
            return true;
        }
        let Some(addr) = self.session.as_ref().and_then(|s| s.addrs.get(&d).cloned()) else {
            warn!(receiver = %d, "no address for receiver");
            return false;
        };
        let generation = self.generation();
        let (ep, hello) = (self.ep.clone(), self.hello.clone());
        let tx = attach(
            &self.tx,
            async move { link::connect(&ep, addr, ALPN_INPUT, &hello).await },
            move |m| Msg::Out(d, generation, m),
        );
        self.outgoing.insert(d, LinkTx { generation, tx });
        true
    }

    /// A message from a receiver (`None`: link closed or failed).
    pub(crate) async fn on_out(&mut self, peer: DeviceId, generation: u64, msg: Option<ToSender>) {
        if self
            .outgoing
            .get(&peer)
            .is_none_or(|l| l.generation != generation)
        {
            return;
        }
        let current = self.target == Some(peer);
        match msg {
            None => {
                self.outgoing.remove(&peer);
                self.paths.remove(&peer);
                if current {
                    self.release_capture(None).await;
                }
            }
            Some(ToSender::Leave { canvas }) if current => self.cross_to(canvas).await,
            Some(ToSender::Denied) if current => {
                info!(receiver = %peer, "control denied");
                self.release_capture(None).await;
            }
            Some(ToSender::Floor { owner }) => self.emit(Event::FloorChanged {
                receiver: peer,
                owner: owner.then_some(self.me),
            }),
            Some(_) => {}
        }
    }

    /// End capturing: release the local grab (cursor at `at`, device-local).
    pub(crate) async fn release_capture(&mut self, at: Option<Point>) {
        self.target = None;
        self.chord.clear();
        if let Some(c) = self.capture.as_mut()
            && let Err(e) = c.release(at).await
        {
            warn!("releasing capture: {e:#}");
        }
    }
}
