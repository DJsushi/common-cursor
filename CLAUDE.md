# common-cursor

- Read `PLAN.md` first. Its "Status" section says what is done and what comes next; keep it current after every agent finishes and every commit. `ARCHITECTURE.md` maps the crates.
- Build, test and lint inside `nix develop`: `nix develop -c scripts/check.sh` (fmt, clippy `-D warnings`, test, doc). Parallel agents set `CARGO_TARGET_DIR=target/agent-<n>`.
- Do not create new markdown files for notes or status. Use `PLAN.md`, `ARCHITECTURE.md` or the existing READMEs.
- Dependency rules (PLAN §3.1) and code quality rules (PLAN §11) are enforced by review. Contracts live in PLAN §5–§9: change them there first, never silently in code.
- Read dependency APIs from `~/.local/share/cargo/registry/src/`, not from memory. iroh 1.x is newer than most training data.
