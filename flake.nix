{
  description = "common-cursor: multi-user software KVM";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { self, nixpkgs }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});

      # Libraries the binary loads at runtime (wayland-client and xkbcommon are dlopen'ed).
      runtimeLibs = pkgs: [
        pkgs.wayland
        pkgs.libxkbcommon
      ];

      # System libraries Tauri 2 links against on Linux.
      tauriLibs =
        pkgs: with pkgs; [
          webkitgtk_4_1
          gtk3
          libsoup_3
          glib
          cairo
          pango
          gdk-pixbuf
          atk
          librsvg
          openssl
        ];
      # Loaded with dlopen by the tray icon.
      uiRuntimeLibs = pkgs: [ pkgs.libayatana-appindicator ];

      # The three-VM test (PLAN.md §12.4): `driverInteractive` for `nix run .#vms`, the test
      # itself for `nix flake check`.
      vmTest =
        pkgs:
        pkgs.testers.runNixOSTest (
          let
            user = "demo";
            # Run a shell command as the desktop user, with its runtime dir.
            asUser = "runuser -u ${user} -- env XDG_RUNTIME_DIR=/run/user/1000";
            node =
              { pkgs, ... }:
              {
                imports = [ self.nixosModules.default ];
                users.users.${user} = {
                  isNormalUser = true;
                  uid = 1000;
                  password = "demo";
                };
                services.xserver.enable = true;
                services.displayManager.plasma-login-manager.enable = true;
                services.desktopManager.plasma6.enable = true;
                services.displayManager.autoLogin = {
                  enable = true;
                  user = user;
                };
                environment.plasma6.excludePackages = [ pkgs.kdePackages.elisa ];

                # mDNS (UDP 5353) and iroh's QUIC ports: the VMs only talk to each other.
                networking.firewall.enable = false;
                # Each VM also has an identical slirp NIC (eth0, 10.0.2.15) holding the default route:
                # send multicast (mDNS) out of the test vlan (eth1) instead.
                networking.interfaces.eth1.ipv4.routes = [
                  {
                    address = "224.0.0.0";
                    prefixLength = 4;
                  }
                ];

                services.common-cursor = {
                  enable = true;
                  relay = "disabled";
                  extraArgs = [ "--handoff-ms" "300" ];
                };
                # Plasma imports its Wayland socket name into the systemd user manager
                # only after this service has started; KWin here always picks wayland-1.
                systemd.user.services.common-cursor.environment = {
                  WAYLAND_DISPLAY = "wayland-1";
                  RUST_LOG = "info,cc_daemon=debug,cc_net=debug,cc_platform_wayland=debug";
                };
                # KWin logs barrier hits ("Activating input capture, crossing barrier ...").
                environment.sessionVariables.QT_LOGGING_RULES = "kwin_inputcapture.debug=true";
                environment.systemPackages = with self.packages.${pkgs.stdenv.hostPlatform.system}; [
                  default
                  ui
                ];

                virtualisation = {
                  memorySize = 3072;
                  cores = 2;
                  # A relative mouse: qemu-vm.nix always adds a usb-tablet (absolute), which
                  # never pushes against a screen edge. Make this one active with
                  # `mouse_set` (see `use_relative_mouse` below).
                  qemu.options = [ "-device virtio-mouse-pci" ];
                };
              };
          in
          {
            name = "common-cursor-smoke";
            nodes = {
              alice = node;
              bob = node;
              carol = node;
            };
            # The interactive driver (`nix run .#vms`) shows QEMU windows and starts no
            # test: call `test_script()` in its REPL to run the scenario.
            testScript = ''
              import re
              import time

              ALL = [alice, bob, carol]

              def cc(m, args, check=True):
                  """Run `common-cursor <args>` as the desktop user."""
                  cmd = "${asUser} common-cursor " + args
                  return m.succeed(cmd) if check else m.execute(cmd)[1]

              def mouse_index(m, pattern):
                  """The QEMU monitor index of the mouse whose name matches `pattern`."""
                  info = m.send_monitor_command("info mice")
                  idx = re.search(r"Mouse #(\d+): .*" + pattern, info)
                  assert idx, "no mouse " + pattern + " in: " + info
                  return idx.group(1)

              def use_relative_mouse(m):
                  """Make the virtio mouse the one `mouse_move` drives (grab the window to use it)."""
                  m.send_monitor_command("mouse_set " + mouse_index(m, "[Vv]irtio"))

              def click(m, x, y):
                  """Left click at pixel (x, y) of the 1280x800 screen (KWin's mode for the VM GPU).

                  Absolute events go through QMP: HMP `mouse_move` is always relative (QEMU
                  routes it to a relative mouse even with the tablet selected)."""
                  ev = lambda t, d: {"type": t, "data": d}
                  m.qmp_client.send("input-send-event", {"events": [
                      ev("abs", {"axis": "x", "value": x * 32767 // 1280}),
                      ev("abs", {"axis": "y", "value": y * 32767 // 800}),
                  ]})
                  for down in (True, False):
                      m.qmp_client.send("input-send-event", {"events": [ev("btn", {"down": down, "button": "left"})]})

              def logged(m, text):
                  """Whether the daemon's journal contains `text`."""
                  return m.execute("${asUser} journalctl --user -u common-cursor --no-pager | grep -q '" + text + "'")[0] == 0

              def allow(m, x, y, until, tries=10):
                  """Click a portal dialog's Allow button at (x, y) until the daemon logs `until`."""
                  for _ in range(tries):
                      click(m, x, y)
                      time.sleep(3)
                      if logged(m, until):
                          return
                  m.screenshot(m.name + "-dialog")
                  raise Exception(m.name + ": no '" + until + "' after clicking Allow")

              def device_id(m):
                  """The short device id from `status`."""
                  found = re.search(r"device\s+(\S+)", cc(m, "status"))
                  assert found, "no device line in status"
                  return found.group(1)

              start_all()
              for m in ALL:
                  m.wait_for_unit("graphical.target")
                  m.wait_until_succeeds("pgrep plasmashell")
                  m.wait_for_unit("common-cursor.service", "${user}")
                  m.wait_until_succeeds("test -S /run/user/1000/common-cursor.sock")

              with subtest("alice hosts, bob joins over the LAN and is approved"):
                  cc(alice, "host smoke --approval")
                  alice_id = device_id(alice)
                  bob.wait_until_succeeds("${asUser} common-cursor sessions | grep -q " + alice_id, timeout=90)
                  cc(bob, "join " + alice_id)
                  alice.wait_until_succeeds("${asUser} common-cursor requests | grep -q '^[0-9]'")
                  req = cc(alice, "requests").split()[0]
                  cc(alice, "approve " + req)
                  bob.wait_until_succeeds("${asUser} common-cursor status | grep -q 'session   smoke'")

              with subtest("bob lets alice control him; bob sits right of alice"):
                  cc(bob, "permit " + alice_id + " always")
                  # Both daemons see each other online before the layout is edited.
                  alice.wait_until_succeeds("${asUser} common-cursor status | grep -c online | grep -q 2")
                  bob_id = device_id(bob)
                  # New members are placed right of the existing ones (`move` would change that).
                  bob.wait_until_succeeds("${asUser} common-cursor status | grep " + bob_id + " | grep -q ' at [1-9][0-9]*,0'")

              # Every daemon asks for input capture at start ("Input Capture Requested", centred,
              # Allow at 875,476); bob's first Enter asks for Remote Control (Allow at 785,465).
              with subtest("the Input Capture dialogs are allowed and alice arms her barrier"):
                  for m in ALL:
                      allow(m, 875, 476, "input capture ready")
                  alice.wait_until_succeeds(
                      "${asUser} journalctl --user -u common-cursor --no-pager | grep -q 'armed 1 portal barriers'"
                  )

              def dump(m):
                  """Print the daemon log and save a screenshot (for a failed step)."""
                  print(m.name + " journal:\n" + m.execute("${asUser} journalctl --user -u common-cursor --no-pager -o cat")[1])
                  print(m.name + " KWin input capture:\n" + m.execute("journalctl --no-pager -o cat | grep -i 'input capture' | tail -20")[1])
                  m.screenshot(m.name + "-failed")

              with subtest("pushing alice's cursor right enters bob, which injects alice's input"):
                  try:
                      use_relative_mouse(alice)
                      # KWin activates only when two motion events in a row sit exactly on the
                      # edge pixel (`EisInputCaptureBarrier::hitTest`); whether a burst of QEMU
                      # motion does that varies, so push until it does.
                      for _ in range(20):
                          for dx in [50] * 10 + [5] * 5:
                              alice.send_monitor_command("mouse_move " + str(dx) + " 0")
                          time.sleep(1)
                          if logged(alice, "entering"):
                              break
                      alice.succeed("${asUser} journalctl --user -u common-cursor --no-pager | grep entering | grep -q " + bob_id)
                      bob.wait_until_succeeds(
                          "${asUser} journalctl --user -u common-cursor --no-pager | grep -q 'sender entered'",
                          timeout=30,
                      )
                      allow(bob, 785, 465, "input injection ready")
                      # Captured motion now reaches bob: alice takes bob's floor.
                      for _ in range(5):
                          alice.send_monitor_command("mouse_move 20 0")
                      bob.wait_until_succeeds("${asUser} common-cursor status | grep -q 'driven by " + alice_id + "'", timeout=30)
                  except Exception:
                      for m in (alice, bob):
                          dump(m)
                      raise

              with subtest("pushing back left leaves bob: bob is free and re-arms"):
                  try:
                      for _ in range(40):
                          alice.send_monitor_command("mouse_move -50 0")
                      bob.wait_until_fails("${asUser} common-cursor status | grep -q 'driven by'", timeout=30)
                      bob.wait_until_succeeds(
                          "${asUser} journalctl --user -u common-cursor --no-pager | grep -c 'armed 1 portal barriers' | grep -q 2"
                      )
                  except Exception:
                      for m in (alice, bob):
                          dump(m)
                      raise
            '';
          }
        );
    in
    {
      packages = forAllSystems (pkgs: rec {
        default = common-cursor;
        # The Tauri UI: the Vite frontend is built first and embedded by Tauri.
        ui = pkgs.rustPlatform.buildRustPackage {
          pname = "common-cursor-ui";
          version = "0.1.0";
          src = nixpkgs.lib.fileset.toSource {
            root = ./.;
            fileset = nixpkgs.lib.fileset.unions [
              ./Cargo.toml
              ./Cargo.lock
              ./clippy.toml
              ./crates
              ./ui
            ];
          };
          cargoLock.lockFile = ./Cargo.lock;
          cargoBuildFlags = [
            "-p"
            "cc-ui"
            "--features"
            "tauri/custom-protocol"
          ];
          doCheck = false;
          # Dependencies come from ui/package-lock.json: no hash to maintain.
          npmDeps = pkgs.importNpmLock { npmRoot = ./ui; };
          npmRoot = "ui";
          nativeBuildInputs = with pkgs; [
            pkg-config
            nodejs
            importNpmLock.npmConfigHook
            wrapGAppsHook3
            copyDesktopItems
          ];
          buildInputs = tauriLibs pkgs ++ uiRuntimeLibs pkgs;
          preBuild = ''
            npm --prefix ui run build
          '';
          desktopItems = [
            (pkgs.makeDesktopItem {
              name = "common-cursor";
              desktopName = "common-cursor";
              comment = "Share your mouse and keyboard between PCs";
              exec = "common-cursor-ui";
              icon = "common-cursor";
              categories = [ "Utility" ];
            })
          ];
          postInstall = ''
            install -Dm644 ui/src-tauri/icons/icon.png $out/share/icons/hicolor/64x64/apps/common-cursor.png
          '';
          # The UI starts `common-cursor daemon` when no daemon runs; the tray needs appindicator.
          preFixup = ''
            gappsWrapperArgs+=(
              --prefix PATH : ${common-cursor}/bin
              --prefix LD_LIBRARY_PATH : ${pkgs.lib.makeLibraryPath (uiRuntimeLibs pkgs)}
            )
          '';
          meta.mainProgram = "common-cursor-ui";
        };
        common-cursor = pkgs.rustPlatform.buildRustPackage {
          pname = "common-cursor";
          version = "0.1.0";
          src = nixpkgs.lib.fileset.toSource {
            root = ./.;
            fileset = nixpkgs.lib.fileset.unions [
              ./Cargo.toml
              ./Cargo.lock
              ./clippy.toml
              ./crates
              # A workspace member: Cargo needs its manifest (it is not built here).
              ./ui/src-tauri
            ];
          };
          cargoLock.lockFile = ./Cargo.lock;
          cargoBuildFlags = [
            "-p"
            "common-cursor"
          ];
          # The gate (`scripts/check.sh`) runs the tests; several need loopback networking.
          doCheck = false;
          nativeBuildInputs = with pkgs; [
            pkg-config
            makeWrapper
          ];
          buildInputs =
            with pkgs;
            [
              dbus
            ]
            ++ runtimeLibs pkgs;
          postFixup = ''
            wrapProgram $out/bin/common-cursor \
              --prefix LD_LIBRARY_PATH : ${pkgs.lib.makeLibraryPath (runtimeLibs pkgs)}
          '';
          meta.mainProgram = "common-cursor";
        };
        # `common-cursor-server` with the embedded relay (feature `relay`).
        server = pkgs.rustPlatform.buildRustPackage {
          pname = "common-cursor-server";
          version = "0.1.0";
          src = common-cursor.src;
          cargoLock.lockFile = ./Cargo.lock;
          cargoBuildFlags = [
            "-p"
            "cc-server"
            "--features"
            "relay"
          ];
          doCheck = false;
          meta.mainProgram = "common-cursor-server";
        };
      });

      # Runs the daemon as a systemd user service of the graphical session.
      nixosModules.default =
        {
          config,
          lib,
          pkgs,
          ...
        }:
        let
          cfg = config.services.common-cursor;
        in
        {
          options.services.common-cursor = {
            enable = lib.mkEnableOption "the common-cursor daemon (user service)";
            package = lib.mkOption {
              type = lib.types.package;
              default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
              defaultText = lib.literalExpression "common-cursor from this flake";
              description = "The common-cursor package.";
            };
            relay = lib.mkOption {
              type = lib.types.str;
              default = "n0";
              description = "`n0` (public relays), `disabled` (LAN only) or comma-separated relay URLs.";
            };
            extraArgs = lib.mkOption {
              type = lib.types.listOf lib.types.str;
              default = [ ];
              description = "Extra arguments for `common-cursor daemon`.";
            };
          };
          config = lib.mkIf cfg.enable {
            environment.systemPackages = [ cfg.package ];
            systemd.user.services.common-cursor = {
              description = "common-cursor daemon";
              wantedBy = [ "graphical-session.target" ];
              partOf = [ "graphical-session.target" ];
              after = [ "graphical-session.target" ];
              serviceConfig = {
                ExecStart = lib.escapeShellArgs (
                  [
                    "${cfg.package}/bin/common-cursor"
                    "daemon"
                    "--relay"
                    cfg.relay
                  ]
                  ++ cfg.extraArgs
                );
                Restart = "on-failure";
                RestartSec = 2;
              };
            };
          };
        };

      # `common-cursor-server` as a system service. Its ticket is in the journal:
      # `journalctl -u common-cursor-server | grep -o 'endpoint[a-z0-9]*' | tail -1`.
      nixosModules.server =
        {
          config,
          lib,
          pkgs,
          ...
        }:
        let
          cfg = config.services.common-cursor-server;
          toml = pkgs.formats.toml { };
          settings = {
            state_dir = "/var/lib/common-cursor-server";
            bind = "0.0.0.0:${toString cfg.port}";
          }
          // cfg.settings;
          relay = settings ? relay_server;
        in
        {
          options.services.common-cursor-server = {
            enable = lib.mkEnableOption "the common-cursor session server";
            package = lib.mkOption {
              type = lib.types.package;
              default = self.packages.${pkgs.stdenv.hostPlatform.system}.server;
              defaultText = lib.literalExpression "common-cursor-server from this flake";
              description = "The common-cursor-server package.";
            };
            port = lib.mkOption {
              type = lib.types.port;
              default = 7777;
              description = "UDP port of the server's iroh endpoint.";
            };
            openFirewall = lib.mkOption {
              type = lib.types.bool;
              default = false;
              description = "Open `port` (UDP), and TCP 80 and 443 when `settings.relay_server` is set.";
            };
            settings = lib.mkOption {
              type = toml.type;
              default = { };
              example = {
                mode = "private";
                allow = [ "<64-char hex device id from `common-cursor status`>" ];
                relay = "disabled";
              };
              description = "The server's TOML config (`state_dir` and `bind` are set by the module).";
            };
          };
          config = lib.mkIf cfg.enable {
            systemd.services.common-cursor-server = {
              description = "common-cursor session server";
              wantedBy = [ "multi-user.target" ];
              wants = [ "network-online.target" ];
              after = [ "network-online.target" ];
              serviceConfig = {
                ExecStart = "${lib.getExe cfg.package} --config ${toml.generate "common-cursor-server.toml" settings}";
                DynamicUser = true;
                StateDirectory = "common-cursor-server";
                Restart = "on-failure";
                RestartSec = 2;
                AmbientCapabilities = lib.optional relay "CAP_NET_BIND_SERVICE";
              };
            };
            networking.firewall = lib.mkIf cfg.openFirewall {
              allowedUDPPorts = [ cfg.port ];
              allowedTCPPorts = lib.optionals relay [
                80
                443
              ];
            };
          };
        };

      # `nix run .#vms`: interactive test driver with alice, bob and carol.
      apps = forAllSystems (pkgs: {
        vms = {
          type = "app";
          program = "${(vmTest pkgs).driverInteractive}/bin/nixos-test-driver";
        };
      });

      # Needs /dev/kvm; heavy (three Plasma VMs).
      checks = forAllSystems (pkgs: {
        smoke = vmTest pkgs;
        # Headless and light: a server VM and a client daemon without a desktop create a session.
        server = pkgs.testers.runNixOSTest {
          name = "common-cursor-server";
          nodes = {
            server = {
              imports = [ self.nixosModules.server ];
              services.common-cursor-server = {
                enable = true;
                openFirewall = true;
                settings.relay = "disabled";
              };
            };
            client = {
              environment.systemPackages = [ self.packages.${pkgs.stdenv.hostPlatform.system}.default ];
            };
          };
          testScript = ''
            cc = "common-cursor --socket /run/cc/common-cursor.sock "
            start_all()
            server.wait_for_unit("common-cursor-server.service")
            ticket = server.wait_until_succeeds(
                "journalctl -u common-cursor-server -o cat | grep -o '^endpoint[a-z0-9]*' | tail -1"
            ).strip()
            client.succeed(
                "systemd-run --unit cc -p RuntimeDirectory=cc -E XDG_RUNTIME_DIR=/run/cc "
                + "common-cursor daemon --no-overlay --no-mdns --relay disabled"
            )
            client.wait_until_succeeds("test -S /run/cc/common-cursor.sock")
            client.succeed(cc + "create " + ticket + " office --tickets")
            client.wait_until_succeeds(cc + "status | grep -q 'session   office.*owner'")
            client.succeed(cc + "invite | grep -q '^cc1'")
            server.succeed("ls /var/lib/common-cursor-server/sessions/*.json")
          '';
        };
      });

      devShells = forAllSystems (pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [
            cargo
            rustc
            clippy
            rustfmt
            rust-analyzer
            pkg-config
            nodejs
          ];
          # wayland/libxkbcommon: overlay (smithay-client-toolkit). dbus: portal tooling
          # (ashpd/zbus and reis are pure Rust and need no system libraries).
          # tauriLibs: the UI (`ui/src-tauri`).
          buildInputs =
            with pkgs;
            [
              wayland
              libxkbcommon
              dbus
            ]
            ++ tauriLibs pkgs;
          # wayland-client, xkbcommon and the tray's appindicator may be dlopen'ed at runtime.
          LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath (runtimeLibs pkgs ++ uiRuntimeLibs pkgs);
          RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
        };
      });
    };
}
