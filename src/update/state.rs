//! Persistent update security state (`updates.json` in the config directory, mode 0600).
//!
//! Kept separate from `config.json` because `AppConfig::load_from` falls back to defaults on
//! malformed JSON, whereas a malformed `updates.json` must fail closed so anti-replay floors
//! cannot be silently reset.

use crate::update::manifest::Target;
use crate::update::version::Version;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub const STATE_FILE: &str = "updates.json";

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingInstall {
    pub from_version: Version,
    pub to_version: Version,
    pub target_path: PathBuf,
    pub staged_path: PathBuf,
    pub backup_path: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelperRefreshRecord {
    pub version: Version,
    pub appimage_path: Option<PathBuf>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateState {
    /// Highest verified release version per target key (`Target::state_key()`). Never decreases.
    pub floors: BTreeMap<String, Version>,
    /// Unix timestamp of the last successful check.
    pub last_check_ok_unix: Option<u64>,
    /// Unix timestamp of the last failed check.
    pub last_check_err_unix: Option<u64>,
    /// Version deferred with "Later" (hides the status bar button; Settings still shows it).
    pub later_version: Option<Version>,
    /// Browser extensions seen connecting over IPC (`"chromium"` / `"firefox"`). `None` means an
    /// older extension connected without reporting its version.
    pub extensions_seen: BTreeMap<String, Option<Version>>,
    /// In-flight or recently swapped install awaiting confirmation on the next launch.
    pub pending_install: Option<PendingInstall>,
    /// Last version (and AppImage path, if applicable) that successfully refreshed native helpers.
    pub helpers_refreshed: Option<HelperRefreshRecord>,
}

impl UpdateState {
    pub fn path_in(config_dir: &Path) -> PathBuf {
        config_dir.join(STATE_FILE)
    }

    /// Loads `updates.json`. A missing file returns default state (no floors yet). A malformed or
    /// unreadable file returns an error naming `path` and stops updates.
    pub fn load_from(path: &Path) -> Result<Self, String> {
        let raw = match fs::read_to_string(path) {
            Ok(s) => s,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => {
                return Err(format!(
                    "Cannot read update state file {}: {e}",
                    path.display()
                ));
            }
        };
        serde_json::from_str(&raw).map_err(|e| {
            format!(
                "Update state file {} is malformed: {e}",
                path.display()
            )
        })
    }

    /// Atomically writes `updates.json` with mode `0600` (temp sibling, `sync_all`, rename,
    /// directory sync).
    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        let parent = path
            .parent()
            .ok_or_else(|| format!("Invalid update state path {}", path.display()))?;
        fs::create_dir_all(parent)
            .map_err(|e| format!("Cannot create {}: {e}", parent.display()))?;

        let data = serde_json::to_string_pretty(self)
            .map_err(|e| format!("Cannot serialize update state: {e}"))?;

        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = parent.join(format!(".{STATE_FILE}.tmp.{}.{seq}", std::process::id()));

        let write_result = (|| -> io::Result<()> {
            let mut opts = OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            let mut file = opts.open(&tmp)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                file.set_permissions(fs::Permissions::from_mode(0o600))?;
            }
            file.write_all(data.as_bytes())?;
            file.write_all(b"\n")?;
            file.sync_all()?;
            drop(file);
            fs::rename(&tmp, path)?;
            if let Ok(dir) = fs::File::open(parent) {
                let _ = dir.sync_all();
            }
            Ok(())
        })();

        if let Err(e) = write_result {
            let _ = fs::remove_file(&tmp);
            return Err(format!(
                "Cannot save update state {}: {e}",
                path.display()
            ));
        }
        Ok(())
    }

    pub fn floor(&self, target: &Target) -> Option<Version> {
        self.floors.get(&target.state_key()).copied()
    }

    /// Advances the floor for `target` monotonically; never decreases an existing floor.
    /// Returns `true` if the floor increased.
    pub fn raise_floor(&mut self, target: &Target, version: Version) -> bool {
        let key = target.state_key();
        match self.floors.get(&key).copied() {
            Some(existing) if existing >= version => false,
            _ => {
                self.floors.insert(key, version);
                true
            }
        }
    }

    /// Persists the updated floor (and optional check timestamp) to `path` before an update is
    /// offered. If writing fails, `self` is left unchanged and an error is returned.
    pub fn persist_verified_floor(
        &mut self,
        path: &Path,
        target: &Target,
        version: Version,
        now_unix: u64,
    ) -> Result<(), String> {
        let mut next = self.clone();
        next.raise_floor(target, version);
        next.last_check_ok_unix = Some(now_unix);
        next.save_to(path)?;
        *self = next;
        Ok(())
    }

    /// Records an extension connection. If an older extension reported no version (`None`), an
    /// already-known version is kept; otherwise the reported version is stored.
    pub fn record_extension(&mut self, browser: &str, version: Option<Version>) -> bool {
        match self.extensions_seen.get(browser) {
            Some(Some(_)) if version.is_none() => false,
            Some(existing) if *existing == version => false,
            _ => {
                self.extensions_seen.insert(browser.to_owned(), version);
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::manifest::BrowserKind;
    use crate::update::package::Package;

    fn appimage_target() -> Target {
        Target::App {
            package: Package::AppImage,
            os: "linux".into(),
            arch: "x86_64".into(),
        }
    }

    #[test]
    fn round_trip_and_mode_0600() {
        let dir = tempfile::tempdir().unwrap();
        let path = UpdateState::path_in(dir.path());

        // Missing file -> empty defaults
        assert_eq!(UpdateState::load_from(&path).unwrap(), UpdateState::default());

        let mut state = UpdateState::default();
        assert!(state.raise_floor(&appimage_target(), Version::new(0, 4, 2)));
        state.last_check_ok_unix = Some(1_800_000_000);
        state.later_version = Some(Version::new(0, 4, 2));
        state.record_extension("chromium", Some(Version::new(0, 4, 1)));
        state.record_extension("firefox", None);
        state.pending_install = Some(PendingInstall {
            from_version: Version::new(0, 4, 1),
            to_version: Version::new(0, 4, 2),
            target_path: PathBuf::from("/tmp/passGUI.AppImage"),
            staged_path: PathBuf::from("/tmp/.passGUI.AppImage.staged"),
            backup_path: PathBuf::from("/tmp/passGUI.AppImage.previous"),
        });
        state.helpers_refreshed = Some(HelperRefreshRecord {
            version: Version::new(0, 4, 1),
            appimage_path: Some(PathBuf::from("/tmp/passGUI.AppImage")),
        });

        state.save_to(&path).unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "updates.json must be mode 0600");
        }

        let loaded = UpdateState::load_from(&path).unwrap();
        assert_eq!(loaded, state);
    }

    #[test]
    fn floors_per_target_never_decrease() {
        let mut state = UpdateState::default();
        let app = appimage_target();
        let ext = Target::Extension {
            browser: BrowserKind::Chromium,
        };

        assert!(state.raise_floor(&app, Version::new(0, 4, 2)));
        assert!(!state.raise_floor(&app, Version::new(0, 4, 2)));
        assert!(!state.raise_floor(&app, Version::new(0, 4, 1)));
        assert_eq!(state.floor(&app), Some(Version::new(0, 4, 2)));

        // Separate target keeps its own floor
        assert_eq!(state.floor(&ext), None);
        assert!(state.raise_floor(&ext, Version::new(0, 4, 1)));
        assert_eq!(state.floor(&ext), Some(Version::new(0, 4, 1)));
        assert_eq!(state.floor(&app), Some(Version::new(0, 4, 2)));
    }

    #[test]
    fn malformed_file_is_refused_and_names_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = UpdateState::path_in(dir.path());
        fs::write(&path, "{not valid json").unwrap();

        let err = UpdateState::load_from(&path).unwrap_err();
        assert!(
            err.contains(&path.display().to_string()),
            "error must name the file: {err}"
        );
    }

    #[test]
    fn write_failure_prevents_floor_update_and_leaves_state_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        // Make the destination path itself a non-empty directory so rename fails reliably even
        // when running as root.
        let path = UpdateState::path_in(dir.path());
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("blocker"), b"x").unwrap();

        let mut state = UpdateState::default();
        let target = appimage_target();
        let res = state.persist_verified_floor(&path, &target, Version::new(0, 4, 2), 1_800_000_000);
        assert!(res.is_err());
        assert_eq!(
            state.floor(&target),
            None,
            "failed save must not advance in-memory floor or offer update"
        );
    }
}
