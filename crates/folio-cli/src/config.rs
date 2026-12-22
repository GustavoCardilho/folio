//! User configuration, shared with the desktop app:
//!
//! - Linux/macOS: `$XDG_CONFIG_HOME/folio/config.toml` (default `~/.config/...`)
//! - Windows: `%APPDATA%\folio\config.toml`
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

pub fn config_dir() -> Option<PathBuf> {
    let non_empty = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = if cfg!(windows) {
        non_empty("APPDATA")?
    } else {
        non_empty("XDG_CONFIG_HOME").or_else(|| non_empty("HOME").map(|h| h.join(".config")))?
    };
    Some(base.join("folio"))
}

pub fn config_path() -> Option<PathBuf> {
    Some(config_dir()?.join("config.toml"))
}

/// Load the config; a missing or unreadable file yields defaults.
pub fn load() -> Config {
    config_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| toml::from_str(&s).ok())
        .unwrap_or_default()
}
