#!/usr/bin/env bash
# Workspace gate (PLAN.md §11). Every agent runs this before reporting done.
# Usage: scripts/check.sh            -> whole workspace, including the UI (needs `nix develop`)
#        scripts/check.sh -p cc-core -> only the given packages (while others are mid-work)
set -euo pipefail
cd "$(dirname "$0")/.."

if [ "$#" -gt 0 ]; then scope=("$@"); fmt_scope=("$@"); else scope=(--workspace); fmt_scope=(--all); fi

cargo fmt "${fmt_scope[@]}" --check
cargo clippy "${scope[@]}" --all-targets --all-features -- -D warnings
# --all-features also regenerates the UI's TypeScript IPC bindings (cc-ipc `ts`).
cargo test "${scope[@]}" --all-features
RUSTDOCFLAGS="-D warnings" cargo doc "${scope[@]}" --no-deps

# Frontend: only for the whole-workspace run (type check, then unit tests).
if [ "$#" -eq 0 ]; then
  [ -d ui/node_modules ] || npm --prefix ui ci
  npm --prefix ui run check
fi
