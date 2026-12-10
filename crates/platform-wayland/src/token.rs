//! Portal restore tokens, persisted so the permission dialog appears only once.
//!
//! Tokens live in `$XDG_STATE_HOME/common-cursor/<name>.token` (default `~/.local/state`), mode
//! 0600. Each token is single-use: the portal returns a fresh one on every successful start,
//! which replaces the stored one.

use std::{
    fs,
    io::Write as _,
    os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _},
    path::PathBuf,
};

/// Directory holding the tokens, or `None` when neither `XDG_STATE_HOME` nor `HOME` is set.
fn dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))?;
    Some(base.join("common-cursor"))
}

/// The stored token `name`, if any.
pub(crate) fn load(name: &str) -> Option<String> {
    let path = dir()?.join(format!("{name}.token"));
    let token = fs::read_to_string(path).ok()?;
    let token = token.trim();
    (!token.is_empty()).then(|| token.to_owned())
}

/// Stores `token` as `name`. Failures are logged, not fatal: the dialog just shows again.
pub(crate) fn store(name: &str, token: &str) {
    let Some(dir) = dir() else {
        tracing::warn!("no XDG_STATE_HOME or HOME: portal restore token not saved");
        return;
    };
    let result = fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .and_then(|()| {
            fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(dir.join(format!("{name}.token")))
        })
        .and_then(|mut f| f.write_all(token.as_bytes()));
    if let Err(e) = result {
        tracing::warn!("saving portal restore token {name}: {e}");
    }
}
