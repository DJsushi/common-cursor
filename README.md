# common-cursor

A multi-user software KVM. People join a **session**, arrange their screens on a shared
**canvas**, and push their mouse cursor off their own screen onto someone else's PC to use mouse
and keyboard there. When several people are on the same PC, one drives the real cursor (the
**floor owner**) and the others show up as labeled **ghost cursors** on an overlay.

Status: **M3**. CLI, desktop UI and standalone server on Wayland (KDE Plasma 6 first, GNOME >= 45
without the overlay). Other platforms come later (`PLAN.md` §2). Design: `PLAN.md`; code map:
`ARCHITECTURE.md`.

## Install

Needs Linux with KDE Plasma >= 6.1 on Wayland, Rust (via [rustup](https://rustup.rs)), and these
build libraries:

```sh
sudo apt install pkg-config libdbus-1-dev libxkbcommon-dev libwayland-dev    # Debian, Ubuntu
sudo dnf install pkgconf-pkg-config dbus-devel libxkbcommon-devel wayland-devel  # Fedora
sudo pacman -S pkgconf dbus libxkbcommon wayland                             # Arch
```

Then install the daemon and CLI (`common-cursor`), and on a server machine optionally the
standalone server (`common-cursor-server`):

```sh
cargo install --locked --git https://github.com/DJsushi/common-cursor common-cursor
cargo install --locked --git https://github.com/DJsushi/common-cursor cc-server
```

Start the daemon with `common-cursor daemon` (or the systemd user service below), then use the
CLI (see "Quick start on two real PCs").

The desktop UI (`common-cursor-ui`) also installs with cargo. Its build runs npm, so it needs
Node.js and the WebKitGTK libraries as well:

```sh
sudo apt install nodejs npm libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev  # Debian, Ubuntu
sudo dnf install nodejs npm webkit2gtk4.1-devel libappindicator-gtk3-devel librsvg2-devel     # Fedora
sudo pacman -S nodejs npm webkit2gtk-4.1 libappindicator-gtk3 librsvg                         # Arch
cargo install --locked --git https://github.com/DJsushi/common-cursor cc-ui
```

It starts `common-cursor daemon` itself when none is running (install `common-cursor` first).
With Nix, `nix run github:DJsushi/common-cursor#ui` needs none of this.

## Build

```fish
nix develop            # Rust toolchain, pkg-config, wayland, libxkbcommon, dbus
cargo build --release  # binary: target/release/common-cursor
scripts/check.sh       # fmt, clippy -D warnings, tests, rustdoc -D warnings
```

Or without a dev shell: `nix build` (result in `./result/bin/common-cursor`) or
`nix run . -- daemon`. The flake also exports `nixosModules.default`:

```nix
{
  imports = [ common-cursor.nixosModules.default ];
  services.common-cursor.enable = true;   # systemd user service of the graphical session
  services.common-cursor.relay = "n0";    # or "disabled", or relay URLs
}
```

## Try it in VMs

`nix run .#vms` starts an interactive NixOS test driver with three Plasma 6 Wayland VMs
(`alice`, `bob`, `carol`; autologin as user `demo`, daemon running as a user service, relays
disabled, firewall off). It needs `/dev/kvm` and a large first build.

```python
start_all()          # in the driver's Python prompt; three QEMU windows open
test_script()        # alternatively: run the scripted smoke scenario below
```

Walkthrough (in each VM, open Konsole; or `alice.shell_interact()` in the driver):

1. On alice: `common-cursor host demo --approval`, then `common-cursor status` (note alice's id).
2. On bob: `common-cursor sessions` (alice's id and `demo` appear via mDNS), then
   `common-cursor join <alice-id>`.
3. On alice: `common-cursor requests`, then `common-cursor approve <request>`.
4. On bob: `common-cursor permit <alice-id> always` (otherwise bob is asked, see
   `common-cursor watch`).
5. On alice: `common-cursor status` shows bob's id; `common-cursor move <bob-id> <x> 0`
   puts bob's screen right of alice's. New members are placed right of the
   existing ones, so bob is usually there already (use `move` to rearrange).
6. The VMs have two mice: the default usb-tablet (absolute) cannot push against an edge. Make
   the relative one active: in the driver, `print(alice.send_monitor_command("info mice"))`,
   then `alice.send_monitor_command("mouse_set <index of the virtio mouse>")`. Click into
   alice's QEMU window to grab the mouse (release with Ctrl+Alt+G) and push right.
7. Every daemon asks for Input Capture when it starts (dialog on each VM); bob also asks for
   Remote Control when alice first arrives: click Allow. Until then alice shows as a ghost
   cursor on bob. Afterwards the cursor appears on bob and `common-cursor status` on bob shows
   `driven by <alice-id>`. Do the same from carol into bob to see a ghost cursor.

`nix flake check` runs the scripted smoke test: all three VMs boot Plasma, the daemons start, alice
hosts, bob joins over mDNS and is approved, bob permits alice and sits right of her, the Input
Capture dialogs are allowed (clicked via QMP), alice arms her barrier, pushing her cursor right
enters bob, bob's Remote Control dialog is allowed and bob reports `driven by <alice-id>`, and
pushing back left frees bob again. Every step is fatal on failure. Not checked by it: where bob's
real cursor ends up, buttons and keys, ghosts, carol.

## Quick start on two real PCs

```fish
common-cursor daemon                     # on both PCs (or enable the NixOS module)
common-cursor host home --tickets        # PC 1
common-cursor invite                     # PC 1: prints a ticket (cc1...)
common-cursor join <ticket>              # PC 2
common-cursor permit <pc1-id> always     # PC 2: let PC 1 control it
common-cursor move <pc2-id> 1920 0       # PC 1: put PC 2 right of PC 1 (ids: `status`)
```

Push the cursor over the right edge of PC 1.

## CLI reference

`common-cursor [--socket PATH] <command>`; the socket defaults to
`$XDG_RUNTIME_DIR/common-cursor.sock` (mode 0600, same user only).

| Command | What it does |
|---|---|
| `daemon [--name N] [--relay R] [--no-mdns] [--no-overlay] [--handoff-ms MS] [--bind ADDR]` | Run the daemon (one per user session). |
| `status` | Device id, platform backend, session, members with canvas positions, network paths (direct or relay, RTT). |
| `host NAME [--approval] [--tickets] [--password-stdin]` | Host a session. Join paths: host approval, invite tickets, password (first line of stdin). Resumes a persisted session of that name. |
| `sessions` | Sessions advertised on the LAN. |
| `join TARGET [--password-stdin]` | Join by invite ticket (`cc1...`) or by the host id from `sessions`. |
| `leave` | Leave the session; stops hosting if you host it. |
| `invite` | Print a one-time, expiring invite ticket for the hosted session. |
| `requests`, `approve ID`, `deny ID` | Pending join requests. |
| `move DEVICE X Y` | Put a device's top-left corner at canvas (X, Y). The layout is mirrored to all members. |
| `permit DEVICE always\|ask\|never` | Whether that device may control this PC (default `ask`). |
| `lock on\|off` | Kick everyone off this PC and deny all control. |
| `watch` | Print events; answer control requests (`a <id>` allow once, `A <id>` always, `d <id>` deny). |
| `answer ID allow-once\|always\|deny` | Answer a control request without `watch`. |

Devices are named by the short id `status` prints. `RUST_LOG=debug` turns on daemon logging.

**Emergency release:** Left Ctrl + Left Shift + Left Alt + Left Meta while your input is being
sent releases it at once.

## Desktop UI

`ui/` is a Tauri 2 app (Vue 3 + Vite + TypeScript) that talks to the same daemon socket as the CLI.
It shows the session, members with path and RTT, a drag-to-arrange layout editor (snapping comes
from `cc-core`), host/join/invite, per-device permissions, and prompts for join requests and
control requests (15 s, then denied). It starts `common-cursor daemon` if none is running. Closing
the window hides it to the tray; tray Quit stops only the UI.

```
nix run .#ui                                  # build and run
nix develop -c npm --prefix ui install        # once, for development
nix develop -c npm --prefix ui run dev        # Vite on :5173, then in a second shell:
nix develop -c cargo run -p cc-ui --no-default-features   # the Tauri shell loads the dev server
nix develop -c npm --prefix ui run check      # vue-tsc + vitest
```

`nix run .#vms` installs the UI in every VM (`common-cursor-ui` in the Plasma menu). The UI is a
workspace member but not a default one: plain `cargo build` skips it so it does not need WebKitGTK;
`scripts/check.sh` covers it. The TypeScript types in `ui/src/ipc/` are generated, never edit them.

## Server and presets

`common-cursor-server` hosts many sessions on one endpoint, so a session stays up while every
PC is off. It persists each session under `state_dir` and prints an endpoint ticket at start.

```toml
# server.toml
state_dir = "/var/lib/common-cursor-server"
bind = "0.0.0.0:7777"        # fixed UDP port for the firewall (default: random)
relay = "n0"                 # like the daemon's --relay
mode = "open"                # "private": only `allow` may connect (closed before Hello)
allow = []                   # 64-char hex ids, `common-cursor status` shows them
# [relay_server]             # embedded iroh-relay (built with `--features relay`)
# hostname = "relay.example.org"
# cert = "/path/fullchain.pem"
# key = "/path/key.pem"      # or acme_contact = "me@example.org" for Let's Encrypt
```

```fish
common-cursor-server --config server.toml                  # prints endpoint…
common-cursor create <endpoint-ticket> office --tickets    # you own the session
common-cursor invite                                       # cc1… ticket for the others
common-cursor preset save desk                             # any member; also apply/delete/list
```

The owner (the creator) approves join requests and creates invites, also when the server is
the coordinator. Every member may move devices and use presets. The last arrangement per set
of online devices is remembered and comes back when that set is online again. `leave` on the
host (or `StopHosting`) ends a session on purpose: members leave and do not rejoin.

On NixOS: `nix build .#server`, or import `nixosModules.server` and set
`services.common-cursor-server = { enable = true; openFirewall = true; settings = { … }; }`
(port 7777 by default). The ticket is in `journalctl -u common-cursor-server`.

## Relay modes and privacy

Devices dial each other by public key over iroh (QUIC, end-to-end encrypted). A connection
starts through a relay and moves to a direct path (LAN or hole punching) when one works.

| `--relay` | Meaning | Who sees what |
|---|---|---|
| `n0` (default) | n0's public relays. Rate-limited, best effort. | The relay operator sees metadata (which keys talk, IP addresses), never content. |
| `https://relay.example.org` (comma-separated list) | Your own `iroh-relay` server. | Only you. |
| `disabled` | LAN only; no relay, no internet. Peers are found by mDNS (UDP 5353) or by ticket addresses. | Nobody. |

On mobile or CGNAT networks hole punching often fails and traffic stays on the relay (tens of ms
latency); `status` shows which path is in use. mDNS discovery can be switched off with `--no-mdns`.

Security rules: only authenticated session members with control permission can inject input;
invite tickets carry a 128-bit one-time secret and expire; passwords are stored as argon2
hashes; the device key and IPC socket are mode 0600; locking, a disconnect or a denial releases
every held key and button.

## Known limits (M1)

- Wayland only (KDE Plasma >= 6.1 for input capture; X11, Windows, macOS, wlroots later).
- GNOME has no layer-shell by default, so no ghost cursor overlay there.
- If the local user moves the controlled PC's own mouse, the owner's tracked position drifts
  until the next handoff warp re-syncs it.
- No clipboard or file transfer.
- Portal dialogs need a human click on first use (Plasma >= 6.7.1 remembers the choice).
- KWin's InputCapture is the shakiest part: capture sessions may end on monitor layout changes.
  The backend recreates them; report it if it stays silent.
- Pointer acceleration may be applied twice to injected motion on the receiver.
- KWin accepts a capture barrier only when it covers a whole screen edge with no other screen
  next to it; partial edges (screens of different heights side by side) fail and are logged.

## Manual checklist for real hardware

Platform probes (KDE Plasma 6 Wayland; portal dialogs need a click). Details:
`crates/platform-wayland/README.md`.

- [ ] `cargo run -p cc-platform-wayland --example probe -- monitors`: one rect per monitor,
  logical px, matching System Settings.
- [ ] `... probe -- capture`: dialog, right-edge `Activated`, input events, emergency chord
  releases near the edge, second activation, no dialog on rerun, survives a monitor change.
- [ ] `... probe -- inject`: dialog, 200 px square, warp, `hello` typed, no dialog on rerun,
  warp onto the second monitor lands exactly.
- [ ] Note whether injected motion is accelerated twice.
- [ ] `cargo run -p cc-overlay --example demo`: three labeled ghosts animate, on every output,
  and clicks pass through them.

End to end, two PCs on the same LAN (`--relay disabled`) and again with a relay:

- [ ] Host, `sessions`, join with approval; join with a ticket; join with a password (wrong
  password fails); a reused or expired ticket fails.
- [ ] `move` changes the layout on every member; an offline member keeps its slot.
- [ ] Push across: cursor, buttons, wheel and typing work on the other PC; leaving back home
  puts the cursor at the right spot and local input works again.
- [ ] `permit ... ask`: the owner is asked (`watch`); `never` shows denied; `always` skips asking.
- [ ] Three PCs: a chained hop A to B to C; two senders on one PC show a ghost for the one
  without the floor; idle handoff after about 300 ms, and not while a key or button is held.
- [ ] `lock on` releases everything held; killing the sender daemon mid-drag releases keys.
- [ ] `status` shows `direct` after a few seconds on a LAN.
