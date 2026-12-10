//! Tauri's build step: embeds the config and capabilities.
//!
//! A production build (feature `custom-protocol`, on by default) embeds `ui/dist`. When it is
//! missing, as in a fresh `cargo install --git … cc-ui`, build it with npm first, so a plain cargo
//! install works for anyone with Node.js. The Nix package and `scripts/check.sh` build it before.

use std::path::Path;
use std::process::Command;

fn main() {
    let ui = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    println!("cargo:rerun-if-changed=../dist/index.html");
    if std::env::var_os("CARGO_FEATURE_CUSTOM_PROTOCOL").is_some()
        && !ui.join("dist/index.html").exists()
    {
        for args in [&["ci", "--no-audit", "--no-fund"][..], &["run", "build"]] {
            let ok = Command::new("npm")
                .args(args)
                .current_dir(&ui)
                .status()
                .is_ok_and(|s| s.success());
            assert!(
                ok,
                "`npm {}` failed in {}: building the UI needs Node.js and npm",
                args.join(" "),
                ui.display()
            );
        }
    }
    tauri_build::build();
}
