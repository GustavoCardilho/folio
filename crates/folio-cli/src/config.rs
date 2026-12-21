//! User configuration at `~/.config/folio/config.toml` (shared with the
//! desktop app).
//!
//! ```toml
//! vault = "/home/me/Obsidian"
//! folder = "Articles"
//! python_engine = "/path/to/folio/python"   # optional
//! ```

use serde::Deserialize;
use std::path::PathBuf;

#[derive(Debug, Default, Deserialize)]
pub struct Config {
    pub vault: Option<PathBuf>,
    pub folder: Option<String>,
    pub python_engine: Option<PathBuf>,
}

pub fn config_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("folio").join("config.toml"))
}

/// Load the config; a missing or unreadable file yields defaults.
pub fn load() -> Config {
    config_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| toml::from_str(&s).ok())
        .unwrap_or_default()
}
