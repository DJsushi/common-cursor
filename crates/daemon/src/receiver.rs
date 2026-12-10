//! Receiver side: senders entering this device, control permission, the lock, and carrying
//! out [`Floor`](cc_core::floor::Floor) actions.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, Instant};

use cc_core::floor::Action;
use cc_core::platform::Inject;
use cc_core::{DeviceId, InputEvent, Point};
use cc_ipc::{ControlAnswer, Event, PermissionLevel, ResponseBody};
use cc_net::link::Link;
use cc_net::wire::{ToReceiver, ToSender};
use tracing::{info, warn};

use crate::actor::{ControlPending, Daemon, InPeer, Injector, LinkTx, Msg, attach, error};

/// Unanswered control requests are denied after this long.
const CONTROL_TIMEOUT: Duration = Duration::from_secs(15);

/// Floor actions kept while the injector starts (the user may be reading a portal dialog).
const MAX_QUEUED: usize = 4096;

/// File (in the state dir) holding control permissions.
const PERMISSIONS_FILE: &str = "permissions.json";

/// Read persisted permissions (empty on any error).
pub(crate) fn load_permissions(state_dir: &Path) -> BTreeMap<DeviceId, PermissionLevel> {
    std::fs::read(state_dir.join(PERMISSIONS_FILE))
        .ok()
        .and_then(|b| serde_json::from_slice::<Vec<(DeviceId, PermissionLevel)>>(&b).ok())
        .map(|v| v.into_iter().collect())
        .unwrap_or_default()
}

impl Daemon {
    /// A sender dialed us. Only online members of our session are kept.
    pub(crate) async fn on_in_connected(&mut self, link: Link<ToReceiver, ToSender>) {
        let peer = link.peer;
        if !self.is_online_member(peer) {
            warn!(%peer, "input connection from a non-member, closing");
            return;
        }
        if self.incoming.contains_key(&peer) {
            self.drop_incoming(peer).await;
        }
        let (name, color) = (link.hello.name.clone(), link.hello.color);
        let generation = self.generation();
        let tx = attach(&self.tx, async move { Ok(link) }, move |m| {
            Msg::In(peer, generation, m)
        });
        self.incoming.insert(
            peer,
            InPeer {
                link: LinkTx { generation, tx },
                name,
                color,
                allowed_once: false,
            },
        );
    }

    /// A message from a sender (`None`: its link closed).
    pub(crate) async fn on_in(&mut self, peer: DeviceId, generation: u64, msg: Option<ToReceiver>) {
        if self
            .incoming
            .get(&peer)
            .is_none_or(|p| p.link.generation != generation)
        {
            return;
        }
        match msg {
            None => {
                info!(%peer, "sender disconnected");
                self.drop_incoming(peer).await;
            }
            Some(ToReceiver::Enter { at }) => self.on_enter(peer, at).await,
            Some(ToReceiver::Input(ev)) => {
                let actions = self.floor.input(peer, ev, Instant::now());
                self.apply(actions).await;
            }
        }
    }

    /// A sender's cursor arrives: check the lock and its permission.
    async fn on_enter(&mut self, peer: DeviceId, at: Point) {
        let Some(p) = self.incoming.get(&peer) else {
            return;
        };
        if self.locked {
            self.deny(peer);
            return;
        }
        let level = self.permissions.get(&peer).copied().unwrap_or_default();
        match level {
            PermissionLevel::Never => self.deny(peer),
            _ if level == PermissionLevel::Always || p.allowed_once => self.enter(peer, at).await,
            _ => {
                if let Some(c) = self.control.values_mut().find(|c| c.device == peer) {
                    c.at = at;
                    return;
                }
                self.next_control += 1;
                let request = self.next_control;
                self.control
                    .insert(request, ControlPending { device: peer, at });
                self.emit(Event::ControlRequest {
                    request,
                    device: peer,
                    name: p.name.clone(),
                });
                let tx = self.tx.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(CONTROL_TIMEOUT).await;
                    let _ = tx.send(Msg::ControlTimeout(request));
                });
            }
        }
    }

    /// Let a permitted sender in. The injector is created here, on the first entry, so a
    /// portal permission dialog shows up when someone first arrives, not mid-input.
    async fn enter(&mut self, peer: DeviceId, at: Point) {
        self.start_injector();
        let Some(p) = self.incoming.get(&peer) else {
            return;
        };
        info!(%peer, ?at, "sender entered");
        let actions = self
            .floor
            .enter(peer, p.name.clone(), p.color, at, Instant::now());
        self.apply(actions).await;
    }

    /// Tell a sender it may not control this device.
    fn deny(&self, peer: DeviceId) {
        info!(%peer, "control denied");
        if let Some(p) = self.incoming.get(&peer) {
            let _ = p.link.tx.send(ToSender::Denied);
        }
    }

    /// Forget a sender: release what it held, close its link.
    pub(crate) async fn drop_incoming(&mut self, peer: DeviceId) {
        self.incoming.remove(&peer);
        self.control.retain(|_, c| c.device != peer);
        let actions = self.floor.disconnect(peer);
        self.apply(actions).await;
    }

    /// Carry out floor actions in order, then update the owner and barriers.
    async fn apply(&mut self, actions: Vec<Action>) {
        let mut owner = self.floor_owner;
        for a in actions {
            match a {
                Action::Inject(_) | Action::Warp(_) => self.perform(a).await,
                Action::SendLeave { to, canvas } => self.send_to(to, ToSender::Leave { canvas }),
                Action::SendFloor { to, owner: o } => {
                    if o {
                        owner = Some(to);
                    }
                    self.send_to(to, ToSender::Floor { owner: o });
                }
                Action::Ghosts(g) => {
                    if let Some(tx) = &self.overlay {
                        let _ = tx.send(g);
                    }
                }
            }
        }
        if !self.floor.has_owner() {
            owner = None;
        }
        if owner != self.floor_owner {
            self.floor_owner = owner;
            self.emit(Event::FloorChanged {
                receiver: self.me,
                owner,
            });
        }
        self.rearm().await;
    }

    /// Send to an incoming sender.
    fn send_to(&self, peer: DeviceId, msg: ToSender) {
        if let Some(p) = self.incoming.get(&peer) {
            let _ = p.link.tx.send(msg);
        }
    }

    /// Start creating the injector in the background, once. The portal may wait for the user
    /// to answer a dialog; the actor must keep serving IPC (e.g. `lock`) and peers meanwhile.
    fn start_injector(&mut self) {
        if !matches!(self.injector, Injector::Idle) {
            return;
        }
        let Some(p) = self.platform.clone() else {
            self.injector = Injector::Failed;
            return;
        };
        self.injector = Injector::Starting(Vec::new());
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let inject = p
                .inject()
                .await
                .inspect_err(|e| warn!("cannot inject input: {e:#}"))
                .ok();
            let _ = tx.send(Msg::InjectReady(inject));
        });
    }

    /// The injector finished starting (`None` = failed): run what queued up meanwhile.
    pub(crate) async fn on_inject_ready(&mut self, inject: Option<Box<dyn Inject>>) {
        let Injector::Starting(queued) = std::mem::replace(&mut self.injector, Injector::Failed)
        else {
            return;
        };
        if let Some(i) = inject {
            info!("input injection ready");
            self.injector = Injector::Ready(i);
            for a in queued {
                self.perform(a).await;
            }
        }
    }

    /// Inject or warp now, or queue it while the injector is starting.
    async fn perform(&mut self, a: Action) {
        if matches!(self.injector, Injector::Idle) {
            self.start_injector();
        }
        match &mut self.injector {
            Injector::Ready(i) => {
                let r = match a {
                    Action::Inject(ev) => i.inject(ev).await,
                    Action::Warp(to) => i.warp(to).await,
                    _ => Ok(()),
                };
                if let Err(e) = r {
                    warn!("inject: {e:#}");
                }
            }
            // Motion beyond the cap is dropped; keys and buttons never are (no stuck keys).
            Injector::Starting(q)
                if q.len() < MAX_QUEUED
                    || !matches!(a, Action::Inject(InputEvent::Motion { .. })) =>
            {
                q.push(a);
            }
            Injector::Starting(_) | Injector::Idle | Injector::Failed => {}
        }
    }

    /// Set a device's control permission (persisted). `never` kicks it if present.
    pub(crate) async fn set_permission(
        &mut self,
        device: DeviceId,
        level: PermissionLevel,
    ) -> ResponseBody {
        self.permissions.insert(device, level);
        self.save_permissions();
        self.emit(Event::StatusChanged(self.status()));
        if level == PermissionLevel::Never && self.incoming.contains_key(&device) {
            let actions = self.floor.disconnect(device);
            self.apply(actions).await;
            self.deny(device);
        }
        ResponseBody::Ok
    }

    /// Persist permissions (best effort, logged).
    fn save_permissions(&self) {
        let list: Vec<_> = self.permissions.iter().collect();
        let r = std::fs::create_dir_all(&self.config.state_dir).and_then(|()| {
            std::fs::write(
                self.config.state_dir.join(PERMISSIONS_FILE),
                serde_json::to_vec_pretty(&list).unwrap_or_default(),
            )
        });
        if let Err(e) = r {
            warn!("saving permissions: {e}");
        }
    }

    /// A client answered a control request.
    pub(crate) async fn answer_control(
        &mut self,
        request: u64,
        answer: ControlAnswer,
    ) -> ResponseBody {
        let Some(c) = self.control.remove(&request) else {
            return error("no such control request (expired?)");
        };
        match answer {
            ControlAnswer::Deny => self.deny(c.device),
            ControlAnswer::AllowOnce | ControlAnswer::Always => {
                if answer == ControlAnswer::Always {
                    self.permissions.insert(c.device, PermissionLevel::Always);
                    self.save_permissions();
                    self.emit(Event::StatusChanged(self.status()));
                }
                if let Some(p) = self.incoming.get_mut(&c.device) {
                    p.allowed_once = true;
                }
                if self.locked {
                    self.deny(c.device);
                } else {
                    self.enter(c.device, c.at).await;
                }
            }
        }
        ResponseBody::Ok
    }

    /// Nobody answered a control request in time: deny.
    pub(crate) fn on_control_timeout(&mut self, request: u64) {
        if let Some(c) = self.control.remove(&request) {
            info!(device = %c.device, "control request timed out");
            self.deny(c.device);
        }
    }

    /// Lock (kick every sender, releasing what it held, deny until unlocked) or unlock.
    pub(crate) async fn lock(&mut self, locked: bool) -> ResponseBody {
        self.locked = locked;
        if locked {
            let ids: Vec<u64> = self.control.keys().copied().collect();
            for id in ids {
                self.on_control_timeout(id);
            }
            let peers: Vec<DeviceId> = self.incoming.keys().copied().collect();
            for p in peers {
                let actions = self.floor.disconnect(p);
                self.apply(actions).await;
                self.deny(p);
            }
        }
        info!(locked, "lock changed");
        self.emit(Event::StatusChanged(self.status()));
        ResponseBody::Ok
    }
}
