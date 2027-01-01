use crate::generator::{PassphraseOptions, PasswordOptions};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeMode {
    #[default]
    System,
    Dark,
    Light,
}

impl ThemeMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Dark => "Dark",
            Self::Light => "Light",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::System => Self::Dark,
            Self::Dark => Self::Light,
            Self::Light => Self::System,
        }
    }
}

/// Which vault passGUI opens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum VaultKind {
    /// The pass store ([`crate::vault::PassBackend`]).
    #[default]
    Pass,
    /// The Orkestia Vault in [`AppConfig::orkestia`].
    Orkestia,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub theme: ThemeMode,
    pub clipboard_clear_secs: u64,
    pub auto_lock_secs: u64,
    pub lock_on_close: bool,
    pub close_to_tray: bool,
    /// Launch hidden in the tray instead of opening the window.
    pub start_in_background: bool,
    pub password_defaults: PasswordOptions,
    pub passphrase_defaults: PassphraseOptions,
    /// Relative entry paths only (never secrets).
    pub recent_entries: Vec<String>,
    /// The store chosen in the onboarding. `--store` beats it; it beats `PASSWORD_STORE_DIR`.
    pub store_dir: Option<String>,
    /// The Orkestia Vault connected in Settings: server, organization, mount. Its API key is in
    /// the desktop keyring, never here.
    pub orkestia: Option<crate::orkestia::Connection>,
    /// That organization's name, for the vault selector.
    pub orkestia_name: String,
    /// The vault opened at launch.
    pub vault: VaultKind,
    /// Opt-in daily background update checks while passGUI is running.
    pub update_checks_daily: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            clipboard_clear_secs: 45,
            auto_lock_secs: 300,
            lock_on_close: true,
            close_to_tray: true,
            start_in_background: false,
            password_defaults: PasswordOptions::default(),
            passphrase_defaults: PassphraseOptions::default(),
            recent_entries: Vec::new(),
            store_dir: None,
            orkestia: None,
            orkestia_name: String::new(),
            vault: VaultKind::Pass,
            update_checks_daily: false,
        }
    }
}

impl AppConfig {
    pub fn config_dir() -> Option<PathBuf> {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
            && !xdg.trim().is_empty()
        {
            return Some(PathBuf::from(xdg).join("passgui"));
        }
        std::env::var("HOME")
            .ok()
            .map(|h| PathBuf::from(h).join(".config").join("passgui"))
    }

    pub fn config_path() -> Option<PathBuf> {
        Self::config_dir().map(|d| d.join("config.json"))
    }

    pub fn load() -> Self {
        Self::config_path()
            .map(|p| Self::load_from(&p))
            .unwrap_or_default()
    }

    pub fn load_from(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        match Self::config_path() {
            Some(path) => self.save_to(&path),
            None => Ok(()),
        }
    }

    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let tmp = path.with_extension("json.tmp");
        let data = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        fs::write(&tmp, data).map_err(|e| e.to_string())?;
        fs::rename(&tmp, path).map_err(|e| e.to_string())?;
        Ok(())
    }

    /// The Orkestia Vault to open at launch, if that's the vault chosen.
    pub fn orkestia_at_launch(&self) -> Option<&crate::orkestia::Connection> {
        self.orkestia
            .as_ref()
            .filter(|_| self.vault == VaultKind::Orkestia)
    }

    pub fn record_recent(&mut self, entry_path: &str) {
        self.recent_entries.retain(|p| p != entry_path);
        self.recent_entries.insert(0, entry_path.to_owned());
        self.recent_entries.truncate(5);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_to_and_load_from_round_trip_and_missing_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("passgui").join("config.json");
        assert_eq!(AppConfig::load_from(&path), AppConfig::default());

        let cfg = AppConfig {
            theme: ThemeMode::Dark,
            store_dir: Some("/tmp/example-store".into()),
            ..Default::default()
        };
        cfg.save_to(&path).unwrap();
        assert_eq!(AppConfig::load_from(&path), cfg);
    }

    #[test]
    fn an_orkestia_vault_is_saved_without_its_key() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let cfg = AppConfig {
            orkestia: Some(crate::orkestia::Connection {
                organization: "0f1e2d3c4b5a69788796a5b4c3d2e1f0".into(),
                ..Default::default()
            }),
            vault: VaultKind::Orkestia,
            ..Default::default()
        };
        cfg.save_to(&path).unwrap();
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.contains("mcp.orkestia.dev"));
        assert!(!raw.to_ascii_lowercase().contains("key"));
        let loaded = AppConfig::load_from(&path);
        assert_eq!(loaded, cfg);
        assert_eq!(loaded.orkestia_at_launch(), cfg.orkestia.as_ref());
        // An older config.json, without these fields, still opens the pass store and keeps daily
        // update checks off.
        std::fs::write(&path, r#"{"theme":"Dark"}"#).unwrap();
        let older = AppConfig::load_from(&path);
        assert_eq!(older.orkestia_at_launch(), None);
        assert!(!older.update_checks_daily);
    }
}
