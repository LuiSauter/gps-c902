//! The optional environment file of `fleet-server` (`docs/config.md`).
//!
//! At startup the binary reads `.env` from the current working directory when it exists
//! (parent directories are not searched). Variables that are already set in the
//! environment win: the file never overrides them. On the office server systemd passes
//! the variables itself, so the file is mainly for local runs.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// The file name read from the working directory.
pub const ENV_FILE_NAME: &str = ".env";

/// Loads `dir/.env` into the process environment without overriding variables that are
/// already set. Returns the path when a file was read, `None` when there is none, and an
/// error naming the file when it cannot be read or parsed.
pub fn load_from(dir: &Path) -> anyhow::Result<Option<PathBuf>> {
    let path = dir.join(ENV_FILE_NAME);
    match dotenvy::from_path(&path) {
        Ok(()) => Ok(Some(path)),
        Err(dotenvy::Error::Io(e)) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(anyhow::anyhow!("{}: {e}", path.display())),
    }
}

/// [`load_from`] the current working directory.
pub fn load() -> anyhow::Result<Option<PathBuf>> {
    load_from(&std::env::current_dir()?)
}
