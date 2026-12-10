# common-cursor — plan

Multi-user software KVM in Rust. People join a **session**, arrange their screens on a shared
**canvas**, and push their mouse cursor off their own screen onto someone else's PC to use mouse
and keyboard there. When several people are on the same PC, one drives the real cursor (the
**floor owner**) and the others appear as labeled **ghost cursors** on an overlay.

Written from scratch. `lan-mouse` (https://github.com/feschber/lan-mouse, GPL-3.0) may be **read**
to learn which portal / Wayland calls are needed, but **no code is copied** from it.

How to use this file:
- Orchestrator: read §1–§4, then §13 and §14 (M1) or §16 (M2 onward). Read other sections only when a subagent asks.
- Subagents: read §1–§12 (skim what is not yours) and your own task in §13.

---

## Status

Orchestrator ledger. A new session reads this first, then `git log --oneline` and `git status`,
and continues from "Next step". Update it after every agent finishes and after every commit.

### M1 agents

| # | Task | Model | State | Commit |
|---|---|---|---|---|
| 1 | Foundation: workspace, `cc-core`, `cc-ipc`, stubs, devShell | opus | done, checked | `d60938c` |
| 4 | `cc-overlay` | sonnet | done, checked | `2b20743` |
| 3 | `cc-platform-wayland` | opus | done, checked (in `nix develop`) | `5e9ad6e` |
| 2 | `cc-net`, `cc-daemon`, `cli` | opus | done, full `check.sh` green (in `nix develop`) | `748433f` |
| 5 | Integration: flake package, VMs, README, full check | sonnet | done | see git log |
| 6 | Opus verifier/fixer: audit, capture-in-VM fix, honest smoke test | opus | done, `nix flake check` green | see git log |

Agent budget: 6 spawned (5 + the 1 extra); none left.

### Next step
- M1 build is complete: Agents 1–6 done and committed, `check.sh` and `nix flake check` green.
- After M1 (orchestrator, no agent): daemon auto-rejoin, `DeviceId` as hex in JSON (§5.1).
- M2 done: prep `f60df0f`, UI agent (Sonnet) `2b4dcd7` + `0c968e2`, orchestrator fix: `Status.permissions` so the UI shows real levels. `check.sh`, `nix build .#ui` and `nix flake check` green. Only compiled, never looked at: every view, the tray, the styling. Run it with `nix run .#ui`.
- M3 done: core `b04c7b8` (orchestrator), agent (Opus) `ac903ce` `81e0939` `b0f72ca` `8ad2608` `a82b214`. `check.sh` and `nix flake check` green (Plasma smoke test + headless `checks.server` VM). Only compiled: embedded relay server (`[relay_server]`), UI create-on-server form and presets panel.
- Published 2026-12-10: public repo https://github.com/DJsushi/common-cursor (`master`), MIT OR Apache-2.0. `cargo install --locked --git … common-cursor` verified from GitHub. No CI yet.
- Next: M4 (§16.4), on hold until the user has Windows/macOS machines (stopped here as asked, 2026-12-10). wlroots/Hyprland could go first: it needs no extra hardware.
- M4: the user has no Windows or macOS machine yet (2026-12-10).
- Remaining is manual: try the real cursor crossing on hardware (`probe capture`, `probe inject`), the
  interactive `nix run .#vms` GUI, relays, and ghosts with two senders (see "Known facts").

### Known facts and open issues

- Build and `scripts/check.sh` need `nix develop` (xkbcommon via pkg-config for smithay). The flake package must provide it.
- mDNS between two daemons on one host did not work (NixOS firewall likely drops UDP 5353). VMs must open UDP 5353 and the iroh ports, or disable the firewall.
- Compiled only, never run: n0/custom relay modes, IPC peer-uid check.
- Run in the Plasma 6.8 VMs (`nix flake check`, passes): portal capture (barrier armed, `Activated`, crossing into bob), RemoteDesktop inject startup, bob `driven by` alice, pushing back frees bob (`Leave`). Seen once on a screenshot: bob's overlay draws alice's ghost. Not checked: real cursor position on bob, buttons/keys, alice's release point.
- KWin facts (from its source, seen in the VMs): a capture barrier must cover a whole screen edge with no neighbouring screen (partial edges are rejected); activation needs two motion events in a row exactly on the edge pixel (`hitTest` uses `==`), so whether a burst of motion triggers it varies (the smoke test pushes until it does); `Activated.cursor_position` is that pixel plus the last delta, so a fast push enters the next device that far in.
- VM test mechanics: KWin runs the VMs at 1280x800 (`virtualisation.resolution` has no effect); HMP `mouse_move` is always relative (QEMU routes it to a relative mouse even with the tablet selected), so dialog clicks go through QMP `input-send-event`.
- Verified on real KDE: `probe monitors`; overlay demo (3 ghosts drawn).
- Unverified on hardware: warp coordinate space in KWin EIS, whether `Disable` re-emits `Disabled`, double pointer acceleration.
- Overlay: no fractional scaling; click-through not checked on screen.
- Daemon: a joined member whose coordinator link drops redials the same address forever (backoff 1 s to 30 s) until `Welcome`, a refusal, `Closed` or `LeaveSession`; status shows no session meanwhile. Input between `Leave` and the next `Enter` is dropped.
- M3 open issues: `FromCoord::Error` has no request id, so a waiting server-session `Invite` takes the next error (`shortcut:` in `daemon/src/session.rs`); preset/decide errors on server sessions are only logged; a server cannot delete a session (only embedded `StopHosting` sends `Closed`).
- `ashpd` 0.14.3 needs the `screencast` feature for `remote_desktop` to compile.

---

## 1. Decisions

| Topic | Decision |
|---|---|
| Platforms | Wayland first: **KDE Plasma 6** via XDG portals (should also work on GNOME ≥ 45). Architecture ready for wlroots/Hyprland, Windows and macOS later (M4). X11 is out of scope. |
| Process model | Headless **daemon** does all the work. **CLI** (M1) and **Tauri + Vue/Vite UI** (M2) are clients talking to the daemon over a local IPC socket. |
| Sessions | Minecraft-like. A **coordinator** owns session state. It runs **embedded** in a member's daemon ("Host session") or **standalone** on a server (M3, many sessions, persistent). |
| Networking | **iroh** 1.x (QUIC). Devices dial each other by public key. Connections start through a relay and switch to a direct path (LAN or hole punching) automatically when one works. All traffic is end-to-end encrypted. |
| Relays | Configurable: **n0 public relays** (default), **custom relay URLs** (e.g. your own server running `iroh-relay`), or **disabled** (LAN only). |
| Identity | Each device has an Ed25519 key = its iroh `EndpointId` = its `DeviceId`. Users' cross-device identity is a later extension. |
| Joining | Host approval click, invite ticket (with an embedded one-time secret), or session password. Configurable per session. Approved devices become trusted and rejoin without asking. |
| Control permission | Joining a session ≠ permission to control a PC. Per device: `always` / `ask` / `never` (default `ask`). Local lock switch kicks everyone off. |
| Layout | One shared **canvas** per session, owned by the coordinator, so placement is mirrored to every member automatically. Chained hops (A → B → C) work naturally. |
| Handoff | Idle timeout: after the owner has been idle for `handoff_idle_ms` (default 300) and holds no keys/buttons, the next sender with input takes over. |
| Code quality | Strict workspace lints (§11), everything documented, TDD for all pure logic. |
| Testing | Unit + in-process multi-node tests; NixOS VMs (via `flake.nix`) to try it out and for end-to-end tests. |

## 2. Milestones

- **M1 — Works between VMs from the CLI.** Core logic, daemon, embedded coordinator, iroh networking, LAN discovery, joining + trust + permissions, shared layout (CLI-editable), KDE capture/injection, Wayland ghost overlay, NixOS VMs. **Detailed in §13.**
- **M2 — UI.** Tauri + Vue/Vite app: session browser (LAN + tickets), host/join, drag-to-arrange layout editor with snapping, join requests, permission prompts, tray icon. IPC types exported to TypeScript.
- **M3 — Server and presets.** Standalone `common-cursor-server`: many sessions, persistence, open/private mode with device allow-list, embedded `iroh-relay`. Named layout presets; last layout remembered per set of online devices.
- **M4 — More platforms.** wlroots/Hyprland (virtual-pointer/keyboard, layer-shell capture), then Windows and macOS (input + overlay).

Out of scope for M1: GUI, standalone server, presets, non-KDE backends, clipboard, file transfer,
arbitrating the controlled PC's own physical mouse (if the local user moves it, the owner's tracked
position drifts until the next handoff warp — document this).

## 3. Architecture

### 3.1 Workspace

```
Cargo.toml                    # workspace, shared lints (§11), edition 2024
flake.nix                     # devShell (build deps) + VM definitions (§12)
clippy.toml                   # allow unwrap/expect in tests
scripts/check.sh              # fmt --check, clippy -D warnings, test, doc -D warnings
ARCHITECTURE.md               # map of crates, data flow, invariants (kept current)
crates/
  core/                       # cc-core: pure logic, no I/O, no runtime. Events, geometry, layout,
                              #   floor control, session state machine, backend traits.
  ipc/                        # cc-ipc: daemon <-> client messages (serde JSON) + async client helper
  net/                        # cc-net: iroh endpoint, relay modes, wire protocols + framing,
                              #   coordinator service (I/O around core::session), LAN discovery
  daemon/                     # cc-daemon (lib): wires platform + net + floor + overlay + IPC server
  cli/                        # binary `common-cursor`: `daemon` subcommand + client subcommands
  platform-wayland/           # Wayland Platform impl. M1: KDE/GNOME portals (InputCapture,
                              #   RemoteDesktop + libei). M4 adds wlroots in this crate.
  overlay/                    # cc-overlay: ghost cursor overlay. M1: Wayland layer-shell.
ui/                           # M2: Tauri 2 + Vue 3 app. `ui/src-tauri` is a workspace member;
                              #   `ui/src/ipc/` holds the ts-rs bindings (`check.sh` regenerates them).
# later: crates/platform-windows, crates/platform-macos, crates/server
```

Dependency rules (enforced by review, keep them):
- `cc-core` depends on nothing project-internal and on no async runtime or OS crate.
- Platform crates and `cc-overlay` depend only on `cc-core` (+ OS crates).
- `cc-net` and `cc-ipc` never depend on platform crates.
- Only `cc-daemon` knows about everything; `cli` depends on `cc-daemon` and `cc-ipc`.
- `ui/src-tauri` depends only on `cc-ipc` and `cc-core`, never on `cc-daemon`.

### 3.2 Processes and threads

- `common-cursor daemon` — one per user session (later: systemd user service / autostart).
  - **Main thread** runs the overlay: `cc_overlay::run(rx)`. If it returns `Err` (no layer-shell, e.g. GNOME) or `--no-overlay` is set, the main thread waits for shutdown instead.
  - **Tokio multi-thread runtime** on a spawned thread runs everything else.
  - Backends with thread-affine OS APIs spawn their own thread internally and use channels. All trait objects are `Send`.
- `common-cursor <command>` — short-lived IPC client (§8).

### 3.3 Data flow

```
             coordinator (embedded in host daemon, or standalone)
             members · join approval · trust · layout (source of truth)
                ▲   │ ALPN common-cursor/coord/1
                │   ▼
Sender daemon ──────── ALPN common-cursor/input/1 (peer-to-peer, iroh picks direct or relay) ───▶ Receiver daemon
capture → resolve barrier via layout → Enter/Input ─────────────────────────────▶ permission → Floor → inject/warp
   ▲                                                                                          └─▶ ghosts → overlay
   └─ release(at) or Enter on next device ◀──────────── Leave{canvas point} ◀────────────────┘
```

The sender is always the hub of its own input: on `Leave`, it resolves the canvas point itself —
back home (release capture, cursor placed at that point) or onto a third device (new `Enter`).

## 4. Glossary

- **Device** — one PC running the daemon. **DeviceId** — 32-byte Ed25519 public key (= iroh `EndpointId`).
- **Session** — a group of devices sharing one canvas. **Member** — a device in a session.
- **Coordinator** — the service owning session state. **Host** — the device whose daemon embeds it.
- **Sender** — device whose user's input is being sent. **Receiver** — device injecting it.
- **Canvas / Layout** — global 2D arrangement of every member's monitors (logical px).
- **Barrier** — a segment of a device's screen border that touches another device on the canvas.
- **Floor / owner** — on a receiver, the one sender currently driving the real cursor and keyboard.
- **Ghost** — overlay cursor of a sender present on a receiver but not owning the floor.

## 5. Core contracts (`cc-core`) — fixed; parallel agents code against these

Errors: `thiserror` enums inside crates; `anyhow::Result` only at trait boundaries and in binaries.
Logging: `tracing`.

### 5.1 Events and geometry

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DeviceId(pub [u8; 32]);          // Display: z-base-32 short form, like iroh
// Serde (shared `hex` helper, also used by `SessionId`): lowercase hex string in human-readable
// formats (JSON: IPC, session files, TS `string`),
// raw bytes in binary ones (postcard wire). JSON also accepts the old number-array form.
// Feature `ts`: `ts-rs` derives for every type the IPC exposes (§9).

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Point { pub x: f64, pub y: f64 }

/// Logical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rect { pub x: f64, pub y: f64, pub w: f64, pub h: f64 }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Edge { Left, Right, Top, Bottom }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Button { Left, Right, Middle, Back, Forward, Other(u32 /* evdev BTN_* */) }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Axis { Vertical, Horizontal }

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum InputEvent {
    /// Relative motion in logical px, already accelerated by the sender's OS.
    Motion { dx: f64, dy: f64 },
    Button { button: Button, pressed: bool },
    /// 120 = one wheel notch; positive = down/right; smooth scroll rounded to 120ths.
    Scroll { axis: Axis, value120: i32 },
    /// Linux evdev keycode (KEY_*) — the wire format on every OS.
    /// No modifier events: receivers derive modifier state from the key stream.
    Key { code: u32, pressed: bool },
}
```

### 5.2 Layout (`cc_core::layout`)

```rust
/// One device's screens. `monitors` are in the device's own logical coordinates
/// (as reported by its Platform); `origin` places that coordinate space on the canvas.
pub struct DeviceScreens { pub device: DeviceId, pub origin: Point, pub monitors: Vec<Rect> }

pub struct Layout { pub version: u64, pub devices: Vec<DeviceScreens> }

/// Segment of `device`'s screen border (device-local coords) that touches another device.
pub struct Barrier { pub id: u32, pub side: Edge, pub start: Point, pub end: Point }

impl Layout {
    /// No overlapping monitors between devices, all numbers finite, ids unique.
    pub fn validate(&self) -> Result<(), LayoutError>;
    /// Which device's monitor contains this canvas point, and the point in that device's coords.
    pub fn resolve(&self, canvas: Point) -> Option<(DeviceId, Point)>;
    pub fn to_canvas(&self, device: DeviceId, local: Point) -> Option<Point>;
    /// Border segments of `device` that touch other devices (touching = within 2 px).
    pub fn barriers(&self, device: DeviceId) -> Vec<Barrier>;
    /// Add a device: right of the right-most device, top-aligned. Bumps version.
    pub fn place_new(&mut self, device: DeviceId, monitors: Vec<Rect>);
    /// Replace a device's monitors (hotplug / first report), keeping its origin. Bumps version.
    pub fn update_monitors(&mut self, device: DeviceId, monitors: Vec<Rect>);
    /// Move a device; rejects overlaps. Bumps version.
    pub fn move_device(&mut self, device: DeviceId, origin: Point) -> Result<(), LayoutError>;
    /// Snap helper for UIs: nudge `origin` so the device touches its nearest neighbour edge
    /// when within `radius` px.
    pub fn snap(&self, device: DeviceId, origin: Point, radius: f64) -> Point;
    pub fn remove(&mut self, device: DeviceId);
}
```

Crossing rule (used by both sides): a point leaving device D's monitors across a barrier is moved
1 px further in the outward direction and then `resolve`d. No device there → no crossing (clamp).

### 5.3 Platform traits (`cc_core::platform`)

```rust
pub enum CaptureEvent {
    /// Local cursor hit a barrier; `at` is the cursor position (device-local coords), usually
    /// just *outside* the screen. Local input is now grabbed: hidden from the local desktop and
    /// delivered as `Input`. Deliberately no barrier id: KWin reports its own internal ids or none
    /// (see §15), so the daemon finds the target by applying the crossing rule to `at`.
    Activated { at: Point },
    Input(InputEvent),
    /// The platform ended the capture on its own (e.g. portal session closed).
    Deactivated,
}

#[async_trait]
pub trait Capture: Send {
    /// Replace the armed barriers. Empty slice disarms.
    async fn set_barriers(&mut self, barriers: &[Barrier]) -> anyhow::Result<()>;
    async fn next(&mut self) -> anyhow::Result<CaptureEvent>;
    /// Stop grabbing. `at`: where to put the local cursor (device-local), if supported.
    async fn release(&mut self, at: Option<Point>) -> anyhow::Result<()>;
}

#[async_trait]
pub trait Inject: Send {
    /// Must ignore releases whose press it never injected; must release all held on drop.
    async fn inject(&mut self, ev: InputEvent) -> anyhow::Result<()>;
    /// Move the real cursor to an absolute device-local position.
    async fn warp(&mut self, to: Point) -> anyhow::Result<()>;
}

#[async_trait]
pub trait Platform: Send + Sync {
    /// e.g. "wayland-portal". Logged at startup.
    fn name(&self) -> &'static str;
    async fn monitors(&self) -> anyhow::Result<Vec<Rect>>;
    async fn capture(&self) -> anyhow::Result<Box<dyn Capture>>;
    async fn inject(&self) -> anyhow::Result<Box<dyn Inject>>;
}
```

Each platform crate exports `pub fn detect() -> Option<Box<dyn Platform>>` (cheap runtime
check, e.g. `WAYLAND_DISPLAY` set + portal interfaces present). The daemon tries detectors in
order and logs the winner. New platforms = new crate + one line in the daemon.

### 5.4 Overlay (`cc-overlay`)

```rust
#[derive(Clone, Debug, PartialEq)]
pub struct Ghost { pub id: DeviceId, pub name: String, pub color: [u8; 3], pub at: Point /* device-local */ }

/// Blocks the calling (main) thread, drawing the latest ghost list. Returns Ok(()) when `rx`
/// closes; returns Err immediately when no overlay is possible on this desktop.
pub fn run(rx: std::sync::mpsc::Receiver<Vec<Ghost>>) -> anyhow::Result<()>;
```

`Ghost` lives in `cc-core` (overlay and floor both use it); `run` lives in `cc-overlay`.

## 6. Floor control (`cc_core::floor`) — pure, deterministic, `now: Instant` passed in

```rust
pub enum Action {
    Inject(InputEvent),
    Warp(Point),
    SendLeave { to: DeviceId, canvas: Point },
    SendFloor { to: DeviceId, owner: bool },
    Ghosts(Vec<Ghost>),
}
impl Floor {
    pub fn new(me: DeviceId, layout: Layout, handoff_idle: Duration) -> Self;
    pub fn set_layout(&mut self, layout: Layout);
    pub fn enter(&mut self, from: DeviceId, name: String, color: [u8; 3], at: Point, now: Instant) -> Vec<Action>;
    pub fn input(&mut self, from: DeviceId, ev: InputEvent, now: Instant) -> Vec<Action>;
    pub fn disconnect(&mut self, from: DeviceId) -> Vec<Action>;
    pub fn has_owner(&self) -> bool;
}
```

Per sender: virtual position (device-local), injected-and-held keys and buttons, last input time.

1. `enter` places the sender at `at`, clamped into this device's monitors. Entering does not take the floor.
2. `Motion` always moves the sender's virtual position, clamped into the union of monitors (nearest monitor when in a gap).
3. Input from S with no owner → S becomes owner: `Warp(S.pos)`, `SendFloor{S,true}`, then inject.
4. Input from the owner → inject; update held sets.
5. Input from S while O owns:
   - O idle ≥ `handoff_idle` **and** O holds nothing → handoff: `SendFloor{O,false}`, `SendFloor{S,true}`, `Warp(S.pos)`, inject.
   - otherwise S is a ghost: motion moves the ghost only; keys/buttons/scroll are dropped and not recorded as held.
6. A release for something the sender does not hold as injected is dropped.
7. Exit: when a motion pushes S's unclamped position across one of this device's barriers and the crossing rule (§5.2) lands on a device → `SendLeave{S, canvas point}`, remove S; if S was owner, inject releases for everything S holds and clear the owner.
8. `disconnect` = exit without `SendLeave`.
9. `Ghosts` lists every present sender except the owner; emitted whenever that list or a position changes.

The daemon disarms its own capture (`set_barriers(&[])`) while `has_owner()` and re-arms after.
This stops injected motion from triggering local barriers.

## 7. Sessions, joining, trust (`cc_core::session` pure; `cc-net` does I/O)

`SessionState` is a pure state machine owned by the coordinator:

- Session: `id`, `name`, join policy `{ approval: bool, tickets: bool, password_hash: Option<String> }`, members, pending join requests, trusted device ids, `Layout`.
- Join request from device D (iroh authenticates D's key) with auth `None | Ticket(secret) | Password(String)`:
  - D trusted → accept.
  - valid unexpired, unused ticket secret (one-time, 10 min default) → accept + trust.
  - password matches (argon2) → accept + trust.
  - else if `approval` → pending; host approves/denies via IPC → accept + trust / reject.
  - else reject.
- On accept: `layout.place_new(D, monitors)`; broadcast members + layout to everyone.
- Layout edits carry the version they were based on; a stale version is rejected and the client gets the current layout (last-write-wins on fresh versions).
- Member disconnect → marked offline, keeps its layout slot (greyed in UI later).
- Embedded coordinator persists session state in `$XDG_STATE_HOME/common-cursor/sessions/<id>.json`.

The host's own daemon is a member like everyone else; it talks to its embedded coordinator through
an in-process implementation of the same client interface (no loopback networking).

Invite **ticket**: an opaque string (`cc1…`) with the host's iroh endpoint address, session id
and an optional one-time secret. It carries a full-entropy secret, so no PAKE is needed.

**LAN discovery** (M1, makes VM testing easy): hosts advertise via mDNS (§8) with endpoint id
and session name. `common-cursor sessions` lists them.

**Control permission** (receiver side, on `Enter` from D): config `permissions.<device> =
always|ask|never`, default `ask`. `ask` → IPC event `ControlRequest`; the client answers
`allow-once | always | deny`; with no client answering within 15 s → deny. Denied → reply `Denied`,
sender releases capture. `common-cursor lock` toggles a local lock: kicks all senders (release
their held input) and denies everything until unlocked.

## 8. Wire protocols (`cc-net`)

- One iroh `Endpoint` per daemon, secret key in `$XDG_DATA_HOME/common-cursor/device.key` (0600).
  Protocols are served with iroh's `Router` + one `ProtocolHandler` per ALPN.
- Relay mode from config: `n0` (default) | `custom = ["https://…"]` | `disabled`, mapped to
  `iroh::RelayMode::{Default, Custom(RelayMap), Disabled}`.
  - `n0` uses the `presets::N0` preset, which also publishes the device's addresses to n0's DNS
    (pkarr). `custom` and `disabled` use `presets::Minimal` plus the relay mode, so nothing goes
    to n0.
  - n0's own docs say its public relays are for development/testing: rate-limited, no uptime
    guarantee. That's acceptable as a zero-config default for a hobby app; the README must say
    so and point to custom relays.
- Members never look each other up by DNS: the coordinator hands every member the others'
  `EndpointAddr` (relay URL + direct addresses). Invite tickets use the `iroh-tickets` crate.
- LAN discovery: `iroh-mdns-address-lookup` with service name `common-cursor`; the hosted
  session's id and name go in the endpoint user data.
- Framing on every stream: `u32` LE length + `postcard` payload. First message both ways is
  `Hello { proto: u16, name: String, color: [u8;3] }`; a mismatched `proto` closes with a clear log.
- **`common-cursor/coord/1`** (member ↔ coordinator, one bi stream):
  - member → coordinator: `Monitors(Vec<Rect>)` (sent before `Join`), `Join { session, auth, addr: EndpointAddr }`, `MoveDevice { base_version, device, origin }` (any device; any member may move any device in M1), `Leave`.
  - coordinator → member: `Welcome { session_name, members, layout }`, `Pending`, `Rejected { reason }`, `Members(Vec<Member>)`, `Layout(Layout)`, `Peers(Vec<EndpointAddr>)` (member addresses for the input protocol).
- **`common-cursor/input/1`** (sender → receiver, one ordered bi stream, kept open):
  - sender → receiver: `Enter { at: Point }`, `Input(InputEvent)`.
  - receiver → sender: `Leave { canvas: Point }`, `Floor { owner: bool }`, `Denied`.
  - One reliable ordered stream on purpose: key releases must never be lost and motion must not overtake clicks.
- Liveness: iroh/QUIC keep-alive 500 ms, idle timeout 2 s → disconnect → release held input on
  both sides.
- Path selection is iroh's job. Watch `Connection::path_events()` / `paths()` (`is_relay()`,
  `rtt(path_id)`); log the current path (direct/relay) and RTT on change; expose it in IPC `Status`.

## 9. IPC (`cc-ipc`)

Unix socket `$XDG_RUNTIME_DIR/common-cursor.sock`, mode 0600, newline-delimited JSON.
`Request { id, body }` → `Response { id, result }`; `Subscribe` turns the connection into an
event stream. Serde enums with `#[serde(tag = "type")]` (M2 generates TypeScript types from them).

Requests: `Status`, `Host { name, policy }`, `StopHosting`, `Sessions` (LAN), `Join { target: Lan(id) | Ticket(String), password }`,
`LeaveSession`, `Invite` (→ ticket), `JoinRequests`, `ApproveJoin(id)`, `DenyJoin(id)`,
`MoveDevice { device, origin }`, `SetPermission { device, level }`, `AnswerControl { request, answer }`,
`Lock(bool)`, `Subscribe`.
Events: `StatusChanged`, `MembersChanged`, `LayoutChanged`, `JoinRequest`, `ControlRequest`, `FloorChanged`, `PathChanged`.

CLI maps 1:1: `common-cursor host|sessions|join|leave|invite|requests|approve|deny|move|permit|lock|status|watch|daemon`.
`watch` prints events and lets you answer `ControlRequest`s interactively.

## 10. Security (must-have)

- Never inject input from a device that is not an authenticated member of the current session with control permission.
- Ticket secrets: 128-bit random, one-time, expiring. Passwords: argon2 hash at rest, compared in constant time.
- Sender-side emergency release: Left Ctrl + Left Shift + Left Alt + Left Meta while capturing → release immediately, not forwarded.
- On SIGINT/SIGTERM, disconnect, lock, or `Denied`: release every held key and button.
- Key file and IPC socket are 0600. IPC trusts only the same Unix user.
- n0 relays see metadata (who talks to whom, IPs), never content. State this in the README.

## 11. Code quality

Root `Cargo.toml`:

```toml
[workspace.lints.rust]
missing_docs = "deny"
unsafe_code = "deny"                       # an FFI crate may opt out locally with SAFETY comments
unreachable_pub = "deny"
[workspace.lints.clippy]
pedantic = { level = "deny", priority = -1 }
missing_docs_in_private_items = "deny"     # "everything documented"
unwrap_used = "deny"
expect_used = "deny"
panic = "deny"
todo = "deny"
dbg_macro = "deny"
print_stdout = "deny"                      # cli crate allows it locally
undocumented_unsafe_blocks = "deny"
[workspace.lints.rustdoc]
broken_intra_doc_links = "deny"
```

`clippy.toml`: `allow-unwrap-in-tests = true`, `allow-expect-in-tests = true`, `allow-panic-in-tests = true`.
Every crate: `[lints] workspace = true`, crate-level `//!` docs explaining its role.

- Module docs explain *why*, item docs explain *what* and invariants. Doc examples for core APIs.
- `ARCHITECTURE.md`: crate map, data flow, invariants. Update it with every structural change.
- TDD for all pure logic (core, session, protocol framing, IPC serde, CLI argument mapping): write the listed tests first, see them fail, then implement.
- Small files: split modules past ~400 lines.
- `scripts/check.sh` must pass before any agent reports done:
  `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace && RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps`.

## 12. Testing strategy

1. **Unit tests** — core (layout, floor, session), framing, IPC serde.
2. **In-process multi-node tests** (`crates/daemon/tests/`) — 3 daemons in one process, fake `Platform` (scripted capture, recording inject), iroh with relays disabled and direct loopback addresses, `handoff_idle_ms = 50`.
3. **Platform probes** (`crates/platform-wayland/examples/probe.rs`, `crates/overlay/examples/demo.rs`) — manual, on a real KDE session.
4. **NixOS VMs** (`flake.nix`):
   - `nix run .#vms` → interactive test driver with 3 VMs (`alice`, `bob`, `carol`), Plasma 6 Wayland autologin, the daemon as a user service, relays disabled (LAN + mDNS). Run `start_all()` and use the QEMU windows.
   - Plasma in a VM: copy the setup of nixpkgs' own `nixos/tests/plasma6.nix` (`services.desktopManager.plasma6.enable`, `services.displayManager.plasma-login-manager.enable`, `services.displayManager.autoLogin`).
   - The VMs need a **relative** mouse so edge barriers fire. nixpkgs' `qemu-vm.nix` always adds `-device usb-tablet` on x86 and has no option to remove it. So add a relative mouse with `virtualisation.qemu.options = [ "-device virtio-mouse-pci" ]` and make it the active one: `machine.send_monitor_command("info mice")`, then `mouse_set <index>`. Grab the window to use it; the QEMU GTK release chord is Ctrl+Alt+G.
   - `nix flake check` → scripted end-to-end smoke test: alice hosts, bob joins via LAN, layout puts bob right of alice, alice's cursor is pushed right with `send_monitor_command("mouse_move 50 0")` (relative motion), bob's daemon log shows `Enter` + injected input. Portal permission dialogs are accepted with `send_key` in the test script.

## 13. M1 subagent tasks

Five subagents. Model per agent is chosen for risk: Opus where mistakes are expensive and hard
to detect (architecture, networking/security, portal/libei code that only a human can test);
Sonnet where the work is well-trodden and easy to verify.

Rules for every agent:
- Edit only the paths you own. If a §5–§9 contract is wrong or missing something, **stop and report**; do not change it unilaterally.
- Set `CARGO_TARGET_DIR=target/agent-<n>` (parallel agents must not block each other on cargo's lock).
- Use these versions (verified to resolve together on 2026-12-10): `iroh` 1.6, `iroh-relay` 1.6, `iroh-tickets` 1.0, `iroh-mdns-address-lookup` 0.6, `ashpd` 0.14 (features `input_capture`, `remote_desktop`), `reis` 0.7 (feature `tokio`), `smithay-client-toolkit` 0.21, `tiny-skia` 0.12, `fontdue` 0.9, `postcard` 1.2, `argon2` 0.6.
- Read dependency APIs from source in `$CARGO_HOME/registry/src/` (on this machine `~/.local/share/cargo/registry/src/`) after `cargo fetch`, not from the web (cheaper, exact version). iroh 1.x is newer than some model training data: always check the real API.
- Sandbox: the user runs the build session with the Bash sandbox disabled, so cargo and nix work normally. If a sandbox is active after all: cargo's home is read-only there (use `CARGO_HOME=$PWD/.cargo-home`, gitignored), and nix commands need the sandbox off for the daemon socket and `~/.cache/nix`.
- With no sandbox, stay inside the project directory and `$TMPDIR`. Never touch the user's other files, global config or the system (no `nix profile install`, no edits outside the repo).
- TDD per §11. Done = `scripts/check.sh` passes (scoped to your crates if others are mid-work).
- Final report ≤ 15 lines: what works, what is only compiled, deviations, open issues, manual test steps added.

### Agent 1 — Foundation · **Opus** · runs alone, first
Owns: workspace root files, `flake.nix` (devShell only), `scripts/`, `ARCHITECTURE.md`, `crates/core`, `crates/ipc`, and **stubs** for `net`, `daemon`, `cli`, `platform-wayland`, `overlay`. Stubs compile, carry crate docs and the §5 signatures, and return `Err`.
- `git init -b master`, `.gitignore` (`/target`, `/result`, `/.cargo-home`).
- devShell: Rust toolchain, `pkg-config`, `wayland`, `libxkbcommon`, `dbus`, plus anything `ashpd`/`reis` need.
- Implement all of `cc-core` (§5, §6, §7 state machine) and `cc-ipc` message types (§9; the async client helper may wait for Agent 2).
- Tests first:
  - layout: `validate` rejects overlap/NaN; `resolve` and `to_canvas` round-trip; `barriers` for side-by-side, offset (partial overlap) and stacked devices; no barrier for non-touching devices; `place_new` placement; `move_device` rejects overlap; `snap`; version bumps.
  - floor: one test per rule 1–9 in §6, including handoff blocked by a held key and by a held button, orphan release dropped, and an exit onto a third device producing the right canvas point.
  - session: each join path (trusted, ticket, expired ticket, reused ticket, password ok/bad, approval approve/deny, rejected); layout edit with stale version; offline member keeps slot.
  - ipc: serde round-trip of every request/event; JSON tag shape snapshot.

### Agents 2, 3, 4 — run in parallel after Agent 1

**Agent 2 — Networking + daemon + CLI · Opus.** Owns `crates/net`, `crates/daemon`, `crates/cli`.
- `cc-net`: endpoint + relay modes (§8), framing, both ALPN protocols, coordinator service around `SessionState` with persistence, tickets, mDNS discovery.
- `cc-daemon`: platform detection list, lazy inject creation on first `Enter`, capture loop (sender side, crossing rule, emergency chord), receiver side (permission check → `Floor` → actions), barrier re-arming on layout change and floor state, overlay channel, IPC server, lock, signal handling, fake `Platform` for tests.
- `cli`: all §9 subcommands, `daemon` runs the daemon (main thread → overlay).
- Tests: framing round-trip and oversize-frame rejection; in-process multi-node suite (§12.2): host + LAN-less join by ticket, approval flow, password flow, unknown device rejected, layout move mirrored to all members, A drives B, C ghosts on B, idle handoff with warp, held key blocks handoff, chained hop A→B→C, return home releases capture at the right point, `never` permission → `Denied`, lock kicks owner and releases keys, disconnect releases keys.

**Agent 3 — Wayland platform · Opus.** Owns `crates/platform-wayland`.
- `detect()`; `monitors()` via `wl_output` + `zxdg_output_v1` (logical geometry).
- Capture: InputCapture portal (`ashpd`) + libei receiver (`reis`, tokio). Needs Plasma ≥ 6.1.
  - Barriers from §5.3 → portal pointer barriers. Portal barriers are **integer** segments that must lie on a zone edge: round and clip, and unit-test that.
  - On `Activated`, never trust the barrier id (KWin 6.7 returns its own ids or none; this crashed lan-mouse 0.11). Emit `Activated { at }` from the cursor position.
  - Release with the `cursor_position` hint.
  - Handle `ZonesChanged`: re-read zones and re-set barriers. If KWin ends the session (seen in lan-mouse issue #512 on monitor layout changes), recreate it with backoff and log it. Never stay silently dead.
  - Use the v2 session API (`create_session2`, restore token + persist mode; Plasma ≥ 6.7.1) when the portal version supports it, and fall back to v1.
- Inject: RemoteDesktop portal + `ConnectToEIS` + libei sender with relative pointer, absolute pointer, keyboard and scroll.
  - Once EIS is connected, never call the portal's `Notify*` methods (the spec forbids mixing them).
  - KWin exposes one absolute device with a region per output: `warp` picks the region containing the target point and sends coordinates in that region's space.
  - Persist the portal restore token in `$XDG_STATE_HOME/common-cursor/` so the dialog appears only once.
  - Track held input; release on drop.
- Tests: unit-test conversions (evdev ↔ libei, scroll units, barrier → portal barrier mapping incl. multi-monitor). `examples/probe.rs`: `probe monitors`, `probe capture` (arms a barrier on the right edge, prints events, releases on the emergency chord), `probe inject` (square motion, warp to centre, types `hello`).
- README: manual test checklist for KDE (portal dialogs need a human click).

**Agent 4 — Overlay · Sonnet.** Owns `crates/overlay`.
- `run()` per §5.4 on Wayland: `smithay-client-toolkit` layer-shell, one surface per output on the `overlay` layer, empty input region, no keyboard interactivity, transparent. `Err` when layer-shell is missing.
- Draw each ghost as an arrow cursor in its color with an outlined name label (`tiny-skia`; `fontdue` + a bundled OFL font). Redraw only on change.
- Map device-local ghost coordinates to the right output via `xdg-output` logical positions.
- Tests: off-screen pixmap rendering (arrow tip color, label present, ghost on second output lands on that surface). `examples/demo.rs` animates three ghosts.

### Agent 5 — Integration + VMs · Sonnet · after 2–4
Owns: `flake.nix` (adds package + VMs), root `README.md`, and small fixes anywhere (each fix listed in its report).
- Flake package for the workspace; NixOS module or test config running the daemon as a user service.
- `nix run .#vms` interactive 3-VM setup and the `nix flake check` smoke test (§12.4).
- Run `scripts/check.sh` on the full workspace and fix what breaks.
- README: what it is, build, `nix run .#vms` walkthrough (host on alice, join on bob, move bob right, push the cursor across), CLI reference, relay modes and their privacy, known limits (§2), merged manual checklist for real hardware.

## 14. Orchestrator runbook (M1)

Orchestrator model: **Sonnet**. Its job is sequencing, short reviews and small fixes, not writing large code.

1. Read §1–§4, §13, §14. Do not read the codebase wholesale; read files only to check a specific report claim.
2. Spawn **Agent 1** (`subagent_type: general-purpose`, `model: opus`). Brief template:
   > You are Agent 1 of the common-cursor M1 build in `/home/djsushi/Dev/Hobby/common-cursor`. Read `PLAN.md` §1–§12, then your task in §13 "Agent 1". Follow the rules at the top of §13. Report in ≤ 15 lines.
3. When it reports: run `scripts/check.sh 2>&1 | tail -40`. If it fails or the report shows contract deviations, continue **the same agent** with `SendMessage` (keeps its context, far cheaper than a new agent). Do not spawn a new agent for a fix.
4. If commits are allowed by the user: commit (`feat: …`, Conventional Commits).
5. Spawn **Agents 2, 3, 4 in one message** (parallel), models per §13, same brief template with their own number.
6. As each finishes: run its crate checks; fix trivial breakages yourself; otherwise `SendMessage` the agent. A contract change requested by an agent is decided by you: update `PLAN.md` §5–§9, then `SendMessage` the affected agents.
7. Commit (if allowed). Spawn **Agent 5** (`model: sonnet`).
8. Final: `scripts/check.sh` must pass. Report to the user: what is verified by tests, what is only compiled, what needs manual testing, and how to start the VMs.

Keep the "Status" section at the top of this file current after every agent report and commit.

Budget guards: at most 5 spawned agents for M1, plus at most 1 extra for a cross-crate fix. Never paste
`PLAN.md` into briefs; point at sections. Ask agents for short reports.

## 15. Risks

- **iroh API drift** — 1.x is recent; agents must read the actual crate source.
- **Portal dialogs** need a human click (restore token avoids repeats). In VM tests, accept them with key presses.
- **InputCapture on KWin** is the shakiest part. Known issues: unreliable barrier ids on 6.7, capture sessions dying on monitor layout changes (lan-mouse #512). Exact edge-pixel and multi-monitor behaviour are untested. Verify early with `probe capture`.
- **GNOME**: layer-shell only exists as an experimental, opt-in Mutter feature (47+), so expect no overlay there.
- **Tauri on Linux (M2)**: WebKitGTK rendering bugs on some GPUs. Workarounds: `__NV_DISABLE_EXPLICIT_SYNC=1` (NVIDIA on Wayland), else `WEBKIT_DISABLE_DMABUF_RENDERER=1`. Generate the TypeScript IPC types with `ts-rs` (12.x).
- **Pointer acceleration**: if KWin re-accelerates injected relative motion, receiver positions drift; the handoff warp re-syncs. Note it if observed.
- **Mobile/CGNAT networks**: hole punching often fails, so traffic stays on the relay (tens of ms latency). Expected; shown in `status`.
- **n0 public relays** are rate-limited and see metadata; offer custom relays prominently.

## 16. M2–M4 plan (rapid mode)

M1 spent 6 agents plus a verification pass. From M2 on the user wants faster progress with the
same quality bar: fewer, larger agents, shorter specs, and contract-level design only. Agents choose
their own internals.

### 16.1 Rules (replace §13's rules and §14's runbook from M2 on)

- **Orchestrator** (Opus, this repo's main session) does the contract work itself before
  spawning. It updates §5–§9 in this file, then makes the type and wire changes in code, with
  tests. After that it spawns one agent for the bulk work. It fixes small breakages itself. Larger
  fixes go back to the same agent through `SendMessage`.
- **Budget:** M2 1 agent, M3 1 agent, M4 2–3 agents. No spare and no verification agent unless
  something is broken.
- **Agents** follow the §13 rules: own paths only, the shared `target/` (only one agent runs at a time, so the cache stays warm; parallel agents would use `target/agent-<n>`), read
  crate source from the cargo registry, TDD for pure logic, `scripts/check.sh` green.
  Reports are at most 10 lines.
- **Agents end clean:** stop every background shell or monitor they started before the final report; the orchestrator stops a finished agent that still shows as running.
- **Quality bar** (unchanged): §11 lints and docs, `check.sh` green before each commit, pure logic
  tested first. Only `nix flake check` is optional per agent; the orchestrator runs it before the
  milestone commit.
- **Agents commit as they go:** one Conventional Commit per working step (scaffold, each feature, packaging), each with the touched parts building and their checks green, and the full `check.sh` green before the last one. Stage only their own paths (never `git add -A`), on the current branch, no push. The orchestrator commits its own work and the "Status" update after each agent.

### 16.2 M2 — UI (1 agent, Sonnet)

**Orchestrator first (inline):**
- `ts-rs` 12 derives on every `cc-ipc` type and the `cc-core` types it exposes, behind a `ts`
  cargo feature (core stays free of it by default). `DeviceId` maps to TS `string` (hex, §5.1).
  A test exports the bindings to `ui/src/ipc/`, and `check.sh` fails if they are stale.
- Add the `ui/src-tauri` crate to §3.1. Dependency rule: it depends only on `cc-ipc` and `cc-core`,
  never on `cc-daemon`.

**Agent (owns `ui/`, `flake.nix` UI parts, README UI section):**
- Tauri 2.12 + Vue 3 + Vite + TypeScript (strict). `ui/src-tauri` is a workspace member under §11 lints.
- Rust bridge, kept thin: one `request(body) → response` command over `cc_ipc::Client`. It
  forwards the `Subscribe` stream as Tauri events and exposes a `snap` command that calls
  `cc_core::Layout::snap`, so snapping logic is not duplicated in TS. If the socket is missing,
  it starts `common-cursor daemon` and retries.
- Views:
  - **Home:** device, session, members (online, direct or relay path, RTT), floor owner, lock switch.
  - **Sessions:** LAN list, join by ticket, password prompt.
  - **Host:** name and policy (approval, tickets, password). **Invite:** ticket with a copy button.
  - **Layout editor:** drag every device's monitors on the canvas, snap while dragging, offline
    devices greyed out. `MoveDevice` is sent on drop. A stale version reloads the layout.
  - **Permissions:** per device `always | ask | never`.
  - **Prompts:** join requests (approve/deny) and `ControlRequest` (allow once / always / deny,
    15 s countdown).
- Tray: lock toggle, show window, quit. Closing the window hides it. Quitting the UI leaves the daemon running.
- Tests: Vitest for pure TS (canvas-to-view scaling, event reducers). `check.sh` gains
  `npm --prefix ui run check` (vue-tsc + vitest). No end-to-end UI tests.
- Nix: devShell gains node and the Tauri/WebKitGTK libs. `packages.ui` builds the app (npm deps
  through `importNpmLock`, so there is no hash to maintain). The VMs get the UI, so `nix run .#vms`
  can be tried with it.

### 16.3 M3 — Standalone server and presets (1 agent, Opus)

**Done by the orchestrator:** the pure core in `cc_core::session::SessionState`, with tests.
- `is_owner`: the creator is the owner.
- Presets: `save_preset`, `apply_preset` (one version bump; refuses an overlapping result),
  `delete_preset`, `presets`.
- The last arrangement per set of online devices (two or more) is remembered after every move
  and preset apply. `join`, `disconnect` and `leave` restore it when exactly that set is online
  again. Callers compare `layout().version` to know whether to broadcast.
- Old session files still load (new fields default to empty). This changes the agent's
  assumption: a session file from before M3 has no owner.

**Contract (agent implements; §7–§9 describe M1, this extends them):**
- `Hello.proto` = 2, because postcard enums are not forward compatible.
- `common-cursor/coord/1`, member → coordinator, new messages:
  - `Create { name, policy: NewPolicy { approval, tickets, password: Option<String> }, addr }`.
    Server only: creates the session (the creator becomes owner and trusted, the password is
    hashed by the server) and joins the creator, answered like `Join`. An embedded coordinator
    answers `Rejected { NotAllowed }`.
  - `Decide { request, approve }` and `Invite`: owner only.
  - `SavePreset { name }`, `ApplyPreset { name }`, `DeletePreset { name }`: any member.
- Coordinator → member:
  - `Welcome` gains `session: SessionId`, `owner: bool` and `presets: Vec<String>`.
  - New: `JoinRequest(JoinRequest)` (to online owners), `Invite { ticket }` (a normal `cc1…`
    ticket with the server's address), `Presets(Vec<String>)` (to everyone on change),
    `Error { message }` (refused owner-only request, unknown or overlapping preset), and
    `Closed`.
  - `Closed` means the session ended on purpose (embedded `StopHosting`, or a server deleting
    it). The member leaves and does not rejoin. This fixes the "retries forever" issue in Status.
- **Server address:** the server prints an `iroh-tickets` endpoint ticket at startup. Users paste it
  into `CreateOnServer`. Session invites from a server are ordinary `cc1…` tickets.
- **Private mode:** connections from devices not on `allow` are closed at accept, before `Hello`.
  **Open mode:** any device may `Create`; joining follows each session's policy.
- **IPC (§9):**
  - New requests: `CreateOnServer { server, name, policy: HostPolicy }`, `SavePreset { name }`,
    `ApplyPreset { name }`, `DeletePreset { name }`.
  - `SessionInfo` gains `owner: bool` and `presets: Vec<String>`.
  - `Invite`, `JoinRequests`, `ApproveJoin` and `DenyJoin` also work for the owner of a
    server-hosted session: the daemon routes them to the coordinator and keeps the requests it
    got.
  - CLI: `create <server-ticket> <name>`, `preset save|apply|delete|list`. UI: a create-on-server
    form in Host, and a presets panel in the layout editor.

**Agent (owns `crates/server` and the M3 changes in `crates/net`, `crates/daemon`, `crates/ipc`,
`crates/cli`, `ui/`, `flake.nix`, README; not `crates/core`: ask if it needs a change):**
- Binary `common-cursor-server` (crate `cc-server`): one iroh endpoint and many `Coordinator`s keyed
  by `SessionId`, dispatched on the first `Join`/`Create`. Every session is persisted under the
  state dir. Its key file lives in the state dir.
- TOML config (`--config`): `state_dir`, `relay` (same modes as the daemon), `mode`, `allow`
  (hex device ids). Optional embedded `iroh-relay` server behind cargo feature `relay`, with
  `[relay_server]` hostname and cert/key paths. ACME only if `iroh-relay` makes it trivial.
- Dependency rule (§3.1): `cc-server` depends on `cc-net` and `cc-core`, never on `cc-daemon`.
- Tests: the multi-node suite with an in-process server node:
  - create, then join by ticket;
  - remote approval by the owner;
  - private mode refuses an unknown device;
  - a preset apply is mirrored to everyone;
  - the remembered layout comes back when a device returns;
  - `Closed` stops the rejoin loop;
  - a non-owner's `Decide`/`Invite` gets `Error`.
- Nix: package `server`, and a `services.common-cursor-server` NixOS module (open firewall UDP
  port option). A VM smoke test with a server node only if cheap.

### 16.4 M4 — More platforms (2–3 agents)

As of 2026-12-10 the user has no Windows or macOS machine; revisit before M4. This
machine can cross-check Windows (`--target x86_64-pc-windows-gnu`), but it cannot build or test macOS.

- **wlroots/Hyprland · Sonnet.** In `crates/platform-wayland`:
  - Capture: layer-shell edge surfaces + pointer-constraints + relative-pointer + keyboard-shortcuts-inhibit.
  - Inject: `wlr-virtual-pointer` + `zwp_virtual_keyboard` (with an xkb keymap).
  - The overlay already uses layer-shell. Add a Sway or Hyprland VM to `nix run .#vms`.
- **Windows · Opus.** `crates/platform-windows`: low-level hooks for capture, `SendInput`
  for inject. The overlay gets a Windows module (layered, topmost, click-through window). IPC uses a
  named pipe on Windows (cfg in `cc-ipc`). The Tauri build runs on Windows too.
- **macOS · Opus, only once a Mac is available.** `crates/platform-macos`: `CGEventTap`,
  `CGEventPost`, overlay `NSWindow`, Accessibility permission flow.
