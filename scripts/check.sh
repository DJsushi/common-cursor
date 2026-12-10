#!/usr/bin/env bash
# Workspace gate (PLAN.md §11). Every agent runs this before reporting done.
# Usage: scripts/check.sh            -> whole workspace
#        scripts/check.sh -p cc-core -> only the given packages (while others are mid-work)
set -euo pipefail
cd "$(dirname "$0")/.."

if [ "$#" -gt 0 ]; then scope=("$@"); fmt_scope=("$@"); else scope=(--workspace); fmt_scope=(--all); fi

cargo fmt "${fmt_scope[@]}" --check
cargo clippy "${scope[@]}" --all-targets -- -D warnings
cargo test "${scope[@]}"
RUSTDOCFLAGS="-D warnings" cargo doc "${scope[@]}" --no-deps
