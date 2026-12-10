# Architecture

Map of the code. The design and its reasons live in `PLAN.md`; this file says where things are
and which invariants the code relies on. Update it with every structural change.

## Crates

| Crate | Path | Role | May depend on |
|---|---|---|---|
| `cc-core` | `crates/core` | Pure logic: ids, geometry, input events, layout + crossing rule, floor control, session state machine, platform traits, `Ghost`. No I/O, no runtime, no clock. | nothing internal |
| `cc-ipc` | `crates/ipc` | Daemon ↔ client JSON messages (`Request`/`Response`/`Event`). | `cc-core` |
| `cc-net` | `crates/net` | iroh endpoint, relay modes, framing, `coord/1` + `input/1` protocols, coordinator service, tickets, mDNS. | `cc-core` |
| `cc-platform-wayland` | `crates/platform-wayland` | `Platform` via XDG portals + libei (KDE/GNOME). | `cc-core` + OS crates |
| `cc-overlay` | `crates/overlay` | Ghost cursor overlay, Wayland layer-shell. | `cc-core` + OS crates |
| `cc-daemon` | `crates/daemon` | Wires everything: platform detection, capture loop, `Floor`, peers, overlay channel, IPC server. | everything |
| `common-cursor` | `crates/cli` | Binary: `daemon` subcommand + IPC client subcommands. | `cc-daemon`, `cc-ipc` |
| `cc-server` | `crates/server` | Binary `common-cursor-server`: one endpoint, many `Coordinator`s keyed by session id (dispatched on the first `Join`/`Create`), TOML config, private mode, optional embedded `iroh-relay` (feature `relay`). | `cc-net`, `cc-core` (never `cc-daemon`) |

`cc-net` and `cc-ipc` never depend on platform crates. Only `cc-daemon` knows everything.

## Modules of `cc-core`

- `id` — `DeviceId` (Ed25519 key bytes, short z-base-32 `Display`).
- `geometry` — `Point`, `Rect` (half-open containment, `clamp` to the last pixel), `Edge`.
- `event` — `InputEvent`, `Button`, `Axis` (evdev codes on the wire).
- `layout` — `Layout`, `DeviceScreens`, `Barrier`, `Layout::crossing` (the crossing rule).
- `floor` — `Floor` state machine and `Action`s (PLAN.md §6 rules 1–9).
- `session` — `SessionState` join/trust/layout state machine, argon2 password helpers.
- `platform` — `Platform`, `Capture`, `Inject`, `CaptureEvent`.

## Data flow

```
coordinator (SessionState, owns Layout) ──coord/1──▶ every member's daemon
sender: Capture ─Activated{at}─▶ Layout::crossing ─▶ input/1 Enter/Input ─▶ receiver
receiver: Floor::{enter,input,disconnect} ─▶ Actions: Inject/Warp (Platform), SendLeave/SendFloor (net), Ghosts (overlay)
sender on Leave{canvas}: Layout::resolve ─▶ home (Capture::release) or next device (Enter)
```

## Invariants

- `cc-core` never reads a clock or does I/O: time is a `now: Instant` argument; randomness
  (session ids, ticket secrets, salts) comes from the caller.
- Layout: devices unique, numbers finite, monitors of different devices never overlap
  (`Layout::validate`). Every mutation bumps `Layout::version`; the coordinator rejects edits
  based on a stale version.
- Barriers are device-local; ids are only unique within one `Layout::barriers` call (backends
  must not rely on them across calls, nor on ids the compositor returns).
- Floor: at most one owner, always a present sender. A sender's held keys/buttons are exactly
  the presses injected for it and not yet released; releases of anything else are dropped; an
  owner that leaves or disconnects gets a release injected for everything it held. Handoff
  only happens when the owner is idle **and** holds nothing.
- The daemon disarms its own capture while `Floor::has_owner()` (injected motion must not hit
  local barriers).
- The actor never awaits a portal permission dialog: `Platform::capture` (at start) and
  `Platform::inject` (on the first `Enter`) run on spawned tasks and report back
  (`Msg::CaptureReady`, `Msg::InjectReady`); floor `Inject`/`Warp` actions queue in order
  until the injector is ready.
- Secrets (`JoinAuth`, IPC `Secret`) never appear in `Debug` output.
- Session persistence (`SessionState` serde) omits pending requests and tickets; call
  `set_all_offline` after loading.
- Owners (creator; an embedded coordinator's host always) approve joins and invite. `Closed`
  ends a session on purpose: members leave and never rejoin; a dropped link without it is
  redialed. Server-hosted owners get `JoinRequest`s over the link and the daemon keeps them.

## Checks

`scripts/check.sh [-p crate …]`: fmt, clippy `-D warnings` (strict lints in the root
`Cargo.toml`), tests, rustdoc `-D warnings`. Parallel agents set `CARGO_TARGET_DIR=target/agent-<n>`.

## Nix

`flake.nix` holds everything (flakes only see git-tracked files, so no extra `.nix` files):
`packages.default` (the workspace binary, wrapped with wayland/xkbcommon on `LD_LIBRARY_PATH`),
`nixosModules.default` (daemon as a systemd user service of `graphical-session.target`),
`packages.server` + `nixosModules.server` (`common-cursor-server` as a system service, `checks.server`
is a light headless VM test of it),
`apps.vms` / `checks.smoke` (three Plasma 6 VMs `alice`/`bob`/`carol`, firewall off, relays
disabled; needs `/dev/kvm`) and `devShells.default`.
