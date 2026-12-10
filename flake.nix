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
    in
    {
      # Agent 5 adds: packages (the workspace), the NixOS daemon service and the VMs (PLAN.md §12).
      devShells = forAllSystems (pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [
            cargo
            rustc
            clippy
            rustfmt
            rust-analyzer
            pkg-config
          ];
          # wayland/libxkbcommon: overlay (smithay-client-toolkit). dbus: portal tooling
          # (ashpd/zbus and reis are pure Rust and need no system libraries).
          buildInputs = with pkgs; [
            wayland
            libxkbcommon
            dbus
          ];
          # wayland-client and xkbcommon may be dlopen'ed at runtime.
          LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath [
            pkgs.wayland
            pkgs.libxkbcommon
          ];
          RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
        };
      });
    };
}
