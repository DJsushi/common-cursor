# cc-platform-wayland

The Wayland `Platform` for common-cursor. It works through XDG desktop portals:

- **Capture** uses the `InputCapture` portal (pointer barriers) and a libei receiver. It needs
  KDE Plasma ≥ 6.1 or GNOME ≥ 45. It uses the v2 session API (restore token, persistent
  permission) when the portal has it, else v1.
- **Injection** uses the `RemoteDesktop` portal with `ConnectToEIS` and a libei sender. Once EIS
  is connected, it never calls the portal's `Notify*` methods.
- **Monitors** come from `wl_output` + `zxdg_output_v1` logical geometry.

All coordinates are the compositor's global logical coordinates. Restore tokens are stored in
`$XDG_STATE_HOME/common-cursor/{input-capture,remote-desktop}.token` (mode 0600). To get the
permission dialogs back, delete these files.

Each backend runs on its own thread with a single-threaded tokio runtime, because reis' event
stream is not `Send`. Each backend also has its own D-Bus connection.

## Manual test checklist (KDE Plasma 6, Wayland)

The portal dialogs need a human click, so these tests are manual. Add `RUST_LOG=debug` for
backend logs. Run them from the workspace root inside `nix develop`.

1. **Monitors.** Run `cargo run -p cc-platform-wayland --example probe -- monitors`.
   - [ ] One `Rect` is printed per monitor, in logical px. With a scaled monitor, the size is
     the scaled size (for example, 4K at 200 % gives 1920×1080).
   - [ ] With two monitors, the positions match the arrangement in System Settings → Display.
2. **Capture.** Run `cargo run -p cc-platform-wayland --example probe -- capture`.
   - [ ] On the first run, the "Input Capture" permission dialog appears. Allow it.
   - [ ] Push the cursor against the right edge of the right-most monitor. `Activated { at }`
     is printed, with `at.x` at or just past the right edge. The local cursor stops moving.
   - [ ] Mouse motion, buttons, the wheel (`value120` ±120 per notch) and keys print as `Input`.
     Keys use evdev codes (for example, `a` = 30).
   - [ ] Press Left Ctrl + Left Shift + Left Alt + Left Meta. "released at …" is printed. The
     cursor comes back near the right edge, and local input works again.
   - [ ] Push against the edge again: capture activates a second time.
   - [ ] Run the probe again: on Plasma ≥ 6.7.1 no dialog appears (restore token).
   - [ ] While the probe runs, change the monitor layout or unplug a monitor. The log shows
     "zones changed" or "session ended … recreating". The barrier works again afterwards.
     Report it if the probe goes silent instead.
   - [ ] Push against the left or top edge: nothing is captured (no barrier there).
3. **Inject.** Run `cargo run -p cc-platform-wayland --example probe -- inject` with a text
   editor open.
   - [ ] On the first run, the "Remote Control" permission dialog appears. Allow it.
   - [ ] The cursor moves in a 200 px square and then jumps to the centre of the first monitor.
   - [ ] Click into the editor within 1 s: `hello` is typed.
   - [ ] Run the probe again: no dialog appears (restore token).
   - [ ] With two monitors, change the probe's warp target to a point on the second monitor.
     The cursor lands exactly there (checks the absolute pointer region choice).
4. **Pointer acceleration.** Note whether injected motion is accelerated a second time (the
   square comes out larger than 200 px). See PLAN.md §15.

## Known limits

- `detect()` only checks `WAYLAND_DISPLAY`. A missing portal shows as an error from
  `capture()` / `inject()`.
- An `Activated` signal without a cursor position is released at once and logged. The barrier
  id from the portal is never used, because KWin 6.7 reports its own ids or none.
- Barrier changes requested while input is captured are applied after the capture ends.
  Re-arming disables the session, and that would end the capture.
- If the injection session dies, `inject()` / `warp()` return errors. The daemon creates a new
  one.
