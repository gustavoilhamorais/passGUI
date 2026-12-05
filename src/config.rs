use crate::generator::{PassphraseOptions, PasswordOptions};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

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
        }
    }
}

impl AppConfig {
    pub fn config_path() -> Option<PathBuf> {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
            && !xdg.trim().is_empty()
        {
            return Some(PathBuf::from(xdg).join("passgui").join("config.json"));
        }
        std::env::var("HOME")
            .ok()
            .map(|h| PathBuf::from(h).join(".config").join("passgui").join("config.json"))
    }

    pub fn load() -> Self {
        let Some(path) = Self::config_path() else {
            return Self::default();
        };
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        let Some(path) = Self::config_path() else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let tmp = path.with_extension("json.tmp");
        let data = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        fs::write(&tmp, data).map_err(|e| e.to_string())?;
        fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn record_recent(&mut self, entry_path: &str) {
        self.recent_entries.retain(|p| p != entry_path);
        self.recent_entries.insert(0, entry_path.to_owned());
        self.recent_entries.truncate(5);
    }
}
