//! Native Messaging host manifests: how a browser learns it may start `passgui-native-host` for
//! passGUI's extension. One small JSON file per browser, in the user's own browser profile
//! folders, so nothing needs root.

use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};

/// The name the extension connects to (`chrome.runtime.connectNative`).
pub const HOST_NAME: &str = "io.github.passgui";
pub const HOST_BINARY: &str = "passgui-native-host";

/// The Chromium extension's ID, fixed by the public `key` in its manifest.
pub const CHROMIUM_EXTENSION_ID: &str = "mbngcdnekchkpiaiogidiodpeaojfeep";
/// The Firefox extension's ID (`browser_specific_settings.gecko.id`).
pub const FIREFOX_EXTENSION_ID: &str = "passgui-extension@io.github.passgui";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Browser {
    pub name: &'static str,
    /// The browser's own folder: present when the browser has been used.
    pub profile_root: PathBuf,
    /// Where its host manifests go.
    pub hosts_dir: PathBuf,
    pub firefox: bool,
}

impl Browser {
    pub fn manifest_path(&self) -> PathBuf {
        self.hosts_dir.join(format!("{HOST_NAME}.json"))
    }
}

/// Every browser passGUI knows where to register with, under `home`.
pub fn known_browsers(home: &Path) -> Vec<Browser> {
    let chromium = |name, root: PathBuf| Browser {
        name,
        hosts_dir: root.join("NativeMessagingHosts"),
        profile_root: root,
        firefox: false,
    };
    if cfg!(target_os = "macos") {
        let support = home.join("Library/Application Support");
        let mozilla = support.join("Mozilla");
        vec![
            chromium("Google Chrome", support.join("Google/Chrome")),
            chromium("Chromium", support.join("Chromium")),
            chromium("Brave", support.join("BraveSoftware/Brave-Browser")),
            chromium("Microsoft Edge", support.join("Microsoft Edge")),
            chromium("Vivaldi", support.join("Vivaldi")),
            Browser {
                name: "Firefox",
                hosts_dir: mozilla.join("NativeMessagingHosts"),
                profile_root: support.join("Firefox"),
                firefox: true,
            },
        ]
    } else {
        let config = home.join(".config");
        vec![
            chromium("Google Chrome", config.join("google-chrome")),
            chromium("Chromium", config.join("chromium")),
            chromium("Brave", config.join("BraveSoftware/Brave-Browser")),
            chromium("Microsoft Edge", config.join("microsoft-edge")),
            chromium("Vivaldi", config.join("vivaldi")),
            Browser {
                name: "Firefox",
                hosts_dir: home.join(".mozilla/native-messaging-hosts"),
                profile_root: home.join(".mozilla/firefox"),
                firefox: true,
            },
        ]
    }
}

/// The browsers that have been used on this computer.
pub fn detected_browsers(home: &Path) -> Vec<Browser> {
    known_browsers(home)
        .into_iter()
        .filter(|b| b.profile_root.is_dir())
        .collect()
}

/// The browsers passGUI is registered with.
pub fn registered_browsers(home: &Path) -> Vec<Browser> {
    known_browsers(home)
        .into_iter()
        .filter(|b| b.manifest_path().is_file())
        .collect()
}

pub fn manifest(host: &Path, firefox: bool) -> String {
    let mut m = json!({
        "name": HOST_NAME,
        "description": "passGUI: passwords and passkeys from your pass store",
        "path": host,
        "type": "stdio",
    });
    if firefox {
        m["allowed_extensions"] = json!([FIREFOX_EXTENSION_ID]);
    } else {
        m["allowed_origins"] = json!([format!("chrome-extension://{CHROMIUM_EXTENSION_ID}/")]);
    }
    serde_json::to_string_pretty(&m).expect("a JSON object") + "\n"
}

/// Registers `host` with every browser in use. Returns the browsers' names.
pub fn install(home: &Path, host: &Path) -> Result<Vec<&'static str>, String> {
    let browsers = detected_browsers(home);
    if browsers.is_empty() {
        return Err("No Chrome, Chromium, Brave, Edge, Vivaldi or Firefox profile found.".into());
    }
    for b in &browsers {
        fs::create_dir_all(&b.hosts_dir)
            .and_then(|()| fs::write(b.manifest_path(), manifest(host, b.firefox)))
            .map_err(|e| format!("{}: {e}", b.name))?;
    }
    Ok(browsers.iter().map(|b| b.name).collect())
}

/// Removes passGUI's manifests from every browser. Returns the browsers' names.
pub fn uninstall(home: &Path) -> Result<Vec<&'static str>, String> {
    let browsers = registered_browsers(home);
    for b in &browsers {
        fs::remove_file(b.manifest_path()).map_err(|e| format!("{}: {e}", b.name))?;
    }
    Ok(browsers.iter().map(|b| b.name).collect())
}

/// Where an AppImage copies `passgui-native-host` and `passgui-launcher`.
pub fn appimage_bin_dir(home: &Path) -> PathBuf {
    home.join(".local/share/passgui/bin")
}

/// Atomically installs `passgui-native-host` (copied from `source`) and `passgui-launcher`
/// (containing `appimage`) into `~/.local/share/passgui/bin`.
pub fn stage_appimage_host(home: &Path, source: &Path, appimage: &Path) -> Result<PathBuf, String> {
    let bin = appimage_bin_dir(home);
    fs::create_dir_all(&bin).map_err(|e| e.to_string())?;
    let pid = std::process::id();

    let host = bin.join(HOST_BINARY);
    let tmp_host = bin.join(format!(".{HOST_BINARY}.{pid}.tmp"));
    let copy_res = (|| -> std::io::Result<()> {
        fs::copy(source, &tmp_host)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&tmp_host, fs::Permissions::from_mode(0o755))?;
        }
        let f = fs::File::open(&tmp_host)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp_host, &host)?;
        Ok(())
    })();
    if let Err(e) = copy_res {
        let _ = fs::remove_file(&tmp_host);
        return Err(format!("copying {HOST_BINARY}: {e}"));
    }

    let launcher = bin.join(LAUNCHER_FILE);
    let tmp_launcher = bin.join(format!(".{LAUNCHER_FILE}.{pid}.tmp"));
    let launcher_res = (|| -> std::io::Result<()> {
        use std::io::Write;
        let mut f = fs::File::create(&tmp_launcher)?;
        f.write_all(appimage.as_os_str().as_encoded_bytes())?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp_launcher, &launcher)?;
        if let Ok(d) = fs::File::open(&bin) {
            let _ = d.sync_all();
        }
        Ok(())
    })();
    if let Err(e) = launcher_res {
        let _ = fs::remove_file(&tmp_launcher);
        return Err(format!("writing {LAUNCHER_FILE}: {e}"));
    }

    Ok(host)
}

/// The host binary browsers should start: the one next to this `passgui`. An AppImage's files
/// move on every launch, so from one the host is copied to `~/.local/share/passgui/bin`, with
/// the AppImage's own path beside it for the host to start passGUI with.
pub fn host_binary(home: &Path) -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let beside = exe.with_file_name(HOST_BINARY);
    if !beside.is_file() {
        return Err(format!(
            "{HOST_BINARY} isn't installed next to {}",
            exe.display()
        ));
    }
    let Some(appimage) = crate::update::package::own_appimage() else {
        return Ok(beside);
    };
    stage_appimage_host(home, &beside, &appimage)
}

/// Next to an installed host: the program that starts passGUI, when it isn't `passgui` beside it.
pub const LAUNCHER_FILE: &str = "passgui-launcher";

/// What Settings → Browser integration shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Setup {
    /// Browsers used on this computer.
    pub detected: Vec<&'static str>,
    /// Browsers that may start passGUI's host.
    pub registered: Vec<&'static str>,
    /// `passgui-native-host` is installed next to this `passgui`.
    pub host_installed: bool,
    /// Installed Flatpak browsers (closed allowlist, confirmed via `flatpak info`).
    pub flatpak: Vec<super::flatpak::FlatpakStatus>,
    /// `passgui-native-relay` is installed next to this `passgui`.
    pub relay_installed: bool,
}

pub fn setup() -> Setup {
    let Some(home) = home_dir() else {
        return Setup::default();
    };
    Setup {
        detected: detected_browsers(&home).iter().map(|b| b.name).collect(),
        registered: registered_browsers(&home).iter().map(|b| b.name).collect(),
        host_installed: std::env::current_exe()
            .is_ok_and(|e| e.with_file_name(HOST_BINARY).is_file()),
        flatpak: super::flatpak::detect_statuses(&home),
        relay_installed: super::flatpak::find_relay_source().is_some(),
    }
}

pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifests_name_the_host_and_only_passguis_extension() {
        let chromium: serde_json::Value =
            serde_json::from_str(&manifest(Path::new("/usr/bin/passgui-native-host"), false))
                .unwrap();
        assert_eq!(chromium["name"], HOST_NAME);
        assert_eq!(chromium["path"], "/usr/bin/passgui-native-host");
        assert_eq!(chromium["type"], "stdio");
        assert_eq!(
            chromium["allowed_origins"],
            json!(["chrome-extension://mbngcdnekchkpiaiogidiodpeaojfeep/"])
        );
        assert!(chromium.get("allowed_extensions").is_none());

        let firefox: serde_json::Value =
            serde_json::from_str(&manifest(Path::new("/h"), true)).unwrap();
        assert_eq!(firefox["allowed_extensions"], json!([FIREFOX_EXTENSION_ID]));
        assert!(firefox.get("allowed_origins").is_none());
    }

    #[test]
    fn installs_for_the_browsers_in_use_and_removes_again() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        assert!(
            install(h, Path::new("/x/passgui-native-host")).is_err(),
            "no browser yet"
        );

        let all = known_browsers(h);
        let chrome = all.iter().find(|b| b.name == "Google Chrome").unwrap();
        let firefox = all.iter().find(|b| b.firefox).unwrap();
        fs::create_dir_all(&chrome.profile_root).unwrap();
        fs::create_dir_all(&firefox.profile_root).unwrap();

        let names = install(h, Path::new("/x/passgui-native-host")).unwrap();
        assert_eq!(names, vec!["Google Chrome", "Firefox"]);
        let written = fs::read_to_string(chrome.manifest_path()).unwrap();
        assert!(written.contains("/x/passgui-native-host"));
        assert!(firefox.manifest_path().is_file());
        assert_eq!(registered_browsers(h).len(), 2);

        assert_eq!(uninstall(h).unwrap(), vec!["Google Chrome", "Firefox"]);
        assert!(registered_browsers(h).is_empty());
        assert!(
            chrome.profile_root.is_dir(),
            "the browser's own folder stays"
        );
    }
}
