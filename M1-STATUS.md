# M1 status ledger

Orchestrator state for the M1 build (PLAN.md §13/§14). A new session reads this file first,
then `git log --oneline` and `git status`, and continues from "Next step".
Update this file after every agent finishes and after every commit.

## Agents

| # | Task | Model | State | Commit |
|---|---|---|---|---|
| 1 | Foundation: workspace, `cc-core`, `cc-ipc`, stubs, devShell | opus | done, checked | `d60938c` |
| 4 | `cc-overlay` | sonnet | done, checked | `2b20743` |
| 3 | `cc-platform-wayland` | opus | done, checked (in `nix develop`) | `5e9ad6e` |
| 2 | `cc-net`, `cc-daemon`, `cli` | opus | done, full `check.sh` green (in `nix develop`) | `748433f` |
| 5 | Integration: flake package, VMs, README, full check | sonnet | **running / unverified** (uncommitted work possible) | none yet |

Agent budget: 5 of 5 spawned, 1 extra allowed for a cross-crate fix (unused).

## Next step

- Agent 5 pending. If the session died while it ran: `git status` to see its uncommitted files
  (`flake.nix`, `README.md`, maybe small fixes). Do NOT respawn blindly. Review the diff, run
  `nix develop -c scripts/check.sh`, then either finish by hand or spawn one Sonnet agent
  with its §13 task plus "continue from the working tree".
- After Agent 5: run `nix develop -c scripts/check.sh`, commit (`feat: ...`), then report to the
  user (§14 step 8): tested vs only compiled vs manual, and how to start the VMs.

## Decisions made during M1 (already applied to PLAN.md)

- §8 wire `MoveDevice` carries `device`.
- §8 `Join` carries `addr: EndpointAddr`; `Monitors` sent before `Join`; new `FromCoord::Peers`.

## Known facts and open issues

- Build and `check.sh` need `nix develop` (xkbcommon via pkg-config for smithay). Flake package must provide it.
- mDNS between two daemons on one host did not work (NixOS firewall likely drops UDP 5353). VMs must open UDP 5353 + iroh ports or disable the firewall.
- Compiled only, never run: portal capture/inject (needs human click on KDE), n0/custom relay modes, IPC peer-uid check, overlay hookup in daemon `run()`.
- Verified on real KDE: `probe monitors`; overlay demo (3 ghosts drawn).
- Unverified on hardware: warp coordinate space in KWin EIS, whether `Disable` re-emits `Disabled`, double pointer acceleration.
- Overlay: no fractional scaling; click-through not checked on screen.
- Daemon: no auto-rejoin if the coordinator drops; input between `Leave` and next `Enter` is dropped.
- `DeviceId` serializes as 32-number array in JSON; consider hex string before M2 (ts-rs).
- Dependency note: `ashpd` needs the `screencast` feature for `remote_desktop` to compile (0.14.3 bug).
