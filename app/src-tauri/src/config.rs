//! Persistent configuration stored at `~/.config/folio/config.toml`.
//!
//! Preserves unrelated keys written by the CLI (such as `py_engine`).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};

pub const DEFAULT_FOLDER: &str = "Articles";

fn default_folder() -> String {
    DEFAULT_FOLDER.to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppConfig {
    pub vault: Option<String>,
    #[serde(default = "default_folder")]
    pub folder: String,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            vault: None,
            folder: default_folder(),
        }
    }
}

impl AppConfig {
    /// Normalize fields: trim whitespace and fall back to `"Articles"` when
    /// `folder` is empty.
    pub fn normalized(&self) -> Self {
        let vault = self
            .vault
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);

        let folder = self.folder.trim();
        let folder = if folder.is_empty() {
            DEFAULT_FOLDER.to_string()
        } else {
            folder.to_string()
        };

        Self { vault, folder }
    }
}

/// Resolve `~/.config/folio/config.toml` (honoring `XDG_CONFIG_HOME` if set).
pub fn default_config_path() -> Result<PathBuf> {
    config_path_from_env(
        env::var_os("XDG_CONFIG_HOME").map(PathBuf::from),
        env::var_os("HOME").map(PathBuf::from),
    )
}

fn config_path_from_env(
    xdg_config_home: Option<PathBuf>,
    home: Option<PathBuf>,
) -> Result<PathBuf> {
    if let Some(xdg) = xdg_config_home.filter(|p| !p.as_os_str().is_empty()) {
        return Ok(xdg.join("folio").join("config.toml"));
    }
    if let Some(home) = home.filter(|p| !p.as_os_str().is_empty()) {
        return Ok(home.join(".config").join("folio").join("config.toml"));
    }
    Err(anyhow!(
        "could not determine config directory: neither XDG_CONFIG_HOME nor HOME is set"
    ))
}

/// Load `AppConfig` from `path`. Returns defaults if the file does not exist.
pub fn load_from(path: &Path) -> Result<AppConfig> {
    if !path.exists() {
        return Ok(AppConfig::default());
    }

    let raw = fs::read_to_string(path)
        .with_context(|| format!("failed to read config file {}", path.display()))?;

    let table: toml::Table = raw
        .parse()
        .with_context(|| format!("failed to parse TOML in {}", path.display()))?;

    let vault = table
        .get("vault")
        .and_then(toml::Value::as_str)
        .map(ToOwned::to_owned);

    let folder = table
        .get("folder")
        .and_then(toml::Value::as_str)
        .map(ToOwned::to_owned)
        .unwrap_or_else(default_folder);

    Ok(AppConfig { vault, folder }.normalized())
}

/// Persist `AppConfig` to `path`, preserving any unrelated keys already present.
pub fn save_to(path: &Path, config: &AppConfig) -> Result<AppConfig> {
    let normalized = config.normalized();

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create config dir {}", parent.display()))?;
    }

    let mut table = if path.exists() {
        let raw = fs::read_to_string(path)
            .with_context(|| format!("failed to read existing config {}", path.display()))?;
        raw.parse::<toml::Table>()
            .with_context(|| format!("failed to parse existing config {}", path.display()))?
    } else {
        toml::Table::new()
    };

    match &normalized.vault {
        Some(v) => {
            table.insert("vault".to_string(), toml::Value::String(v.clone()));
        }
        None => {
            table.remove("vault");
        }
    }
    table.insert(
        "folder".to_string(),
        toml::Value::String(normalized.folder.clone()),
    );

    let serialized =
        toml::to_string_pretty(&table).context("failed to serialize config to TOML")?;

    let tmp_path = path.with_extension("toml.tmp");
    fs::write(&tmp_path, serialized)
        .with_context(|| format!("failed to write temp config {}", tmp_path.display()))?;
    fs::rename(&tmp_path, path)
        .with_context(|| format!("failed to replace config {}", path.display()))?;

    Ok(normalized)
}

pub fn load() -> Result<AppConfig> {
    let path = default_config_path()?;
    load_from(&path)
}

pub fn save(config: &AppConfig) -> Result<AppConfig> {
    let path = default_config_path()?;
    save_to(&path, config)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn missing_file_returns_defaults() {
        let dir = tempdir().unwrap();
        let cfg = load_from(&dir.path().join("config.toml")).unwrap();
        assert_eq!(cfg.vault, None);
        assert_eq!(cfg.folder, "Articles");
    }

    #[test]
    fn save_and_load_roundtrip() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("folio").join("config.toml");

        let saved = save_to(
            &path,
            &AppConfig {
                vault: Some("  /home/user/Vault  ".to_string()),
                folder: "  Papers  ".to_string(),
            },
        )
        .unwrap();

        assert_eq!(saved.vault.as_deref(), Some("/home/user/Vault"));
        assert_eq!(saved.folder, "Papers");

        let loaded = load_from(&path).unwrap();
        assert_eq!(loaded, saved);
    }

    #[test]
    fn blank_folder_falls_back_to_articles() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("config.toml");

        let saved = save_to(
            &path,
            &AppConfig {
                vault: Some("/vault".to_string()),
                folder: "   ".to_string(),
            },
        )
        .unwrap();

        assert_eq!(saved.folder, "Articles");
        assert_eq!(load_from(&path).unwrap().folder, "Articles");
    }

    #[test]
    fn save_preserves_unrelated_cli_keys() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, "py_engine = \"/opt/folio/python\"\ncrossref = true\n").unwrap();

        save_to(
            &path,
            &AppConfig {
                vault: Some("/home/user/Obsidian".to_string()),
                folder: "Articles".to_string(),
            },
        )
        .unwrap();

        let raw = fs::read_to_string(&path).unwrap();
        let table: toml::Table = raw.parse().unwrap();
        assert_eq!(
            table.get("py_engine").and_then(toml::Value::as_str),
            Some("/opt/folio/python")
        );
        assert_eq!(
            table.get("crossref").and_then(toml::Value::as_bool),
            Some(true)
        );
        assert_eq!(
            table.get("vault").and_then(toml::Value::as_str),
            Some("/home/user/Obsidian")
        );
        assert_eq!(
            table.get("folder").and_then(toml::Value::as_str),
            Some("Articles")
        );
    }

    #[test]
    fn resolves_xdg_and_home_paths() {
        let xdg = config_path_from_env(
            Some(PathBuf::from("/custom/config")),
            Some(PathBuf::from("/home/u")),
        )
        .unwrap();
        assert_eq!(xdg, PathBuf::from("/custom/config/folio/config.toml"));

        let fallback = config_path_from_env(None, Some(PathBuf::from("/home/u"))).unwrap();
        assert_eq!(fallback, PathBuf::from("/home/u/.config/folio/config.toml"));

        assert!(config_path_from_env(None, None).is_err());
    }
}
