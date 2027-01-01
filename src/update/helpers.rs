//! Post-upgrade native helper refresh (AppImage host/launcher and Flatpak relay), `.deb`
//! download handoff directory, and browser extension ZIP handoff.

use crate::browser::{flatpak, hosts};
use crate::update::manifest::BrowserKind;
use crate::update::package::Package;
use crate::update::state::{HelperRefreshRecord, UpdateState};
use crate::update::version::Version;
use std::fs;
use std::path::{Path, PathBuf};

/// `$XDG_DATA_HOME/passgui/updates` (or `$HOME/.local/share/passgui/updates`), created with mode
/// `0700` for verified `.deb` packages and extension ZIPs.
pub fn updates_download_dir(home: &Path) -> Result<PathBuf, String> {
    let base = flatpak::data_home(home);
    let dir = base.join("passgui/updates");
    fs::create_dir_all(&dir).map_err(|e| format!("creating {}: {e}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("setting mode 0700 on {}: {e}", dir.display()))?;
    }
    Ok(dir)
}

/// Removes already-installed `.deb` files (`version <= installed`) from `updates_dir`.
pub fn cleanup_installed_debs(updates_dir: &Path, installed: Version) {
    let Ok(entries) = fs::read_dir(updates_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if let Some(ver) = parse_deb_filename_version(name_str)
            && ver <= installed
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Extracts `<version>` from `passgui_<version>_<arch>.deb`.
pub fn parse_deb_filename_version(name: &str) -> Option<Version> {
    let rest = name.strip_prefix("passgui_")?;
    let rest = rest.strip_suffix(".deb")?;
    let (ver_str, _arch) = rest.split_once('_')?;
    ver_str.parse().ok()
}

/// Shell command presented to `.deb` users for manual installation (never executed by passGUI).
pub fn apt_install_command(deb_path: &Path) -> String {
    format!("sudo apt install {}", shell_quote(deb_path))
}

fn shell_quote(path: &Path) -> String {
    let s = path.to_string_lossy();
    if !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'-' | b'_' | b'+'))
    {
        s.into_owned()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// Manual reload instructions for verified browser extension ZIPs (passGUI never extracts them).
pub fn extension_reload_steps(browser: BrowserKind) -> &'static str {
    match browser {
        BrowserKind::Chromium => {
            "Unzip the verified file, then open chrome://extensions (or your Chromium browser's \
             Extensions page), enable Developer mode, and click Load unpacked (or reload your \
             existing unpacked folder after replacing its files)."
        }
        BrowserKind::Firefox => {
            "Unzip the verified file, then open about:debugging → This Firefox → Load Temporary \
             Add-on and select manifest.json inside the extracted folder."
        }
    }
}

/// Summary of what [`refresh_helpers_if_needed`] updated.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RefreshReport {
    pub host_refreshed: bool,
    pub relay_refreshed: bool,
    pub skipped_already_current: bool,
}

/// Refreshes already-installed native helpers when the running version or AppImage path differs
/// from `state.helpers_refreshed`:
/// - AppImage: atomically updates `~/.local/share/passgui/bin/passgui-native-host` and
///   `passgui-launcher`, ONLY if already installed there.
/// - AppImage and `.deb`: atomically refreshes the staged Flatpak relay via
///   [`flatpak::stage_relay`], ONLY if already staged.
/// - Never touches browser manifests or Flatpak override files.
/// - Records `state.helpers_refreshed` only when every applicable refresh succeeds.
#[allow(clippy::too_many_arguments)]
pub fn refresh_helpers_if_needed(
    package: Package,
    version: Version,
    appimage_path: Option<&Path>,
    home: &Path,
    host_source: Option<&Path>,
    relay_source: Option<&Path>,
    state: &mut UpdateState,
    state_path: Option<&Path>,
) -> Result<RefreshReport, String> {
    let desired = HelperRefreshRecord {
        version,
        appimage_path: appimage_path.map(Path::to_path_buf),
    };
    if state.helpers_refreshed.as_ref() == Some(&desired) {
        return Ok(RefreshReport {
            skipped_already_current: true,
            ..Default::default()
        });
    }

    let mut report = RefreshReport::default();

    // 1. AppImage copied native host + launcher (only if already installed).
    if package == Package::AppImage
        && let Some(appimage) = appimage_path
    {
        let bin_dir = hosts::appimage_bin_dir(home);
        let copied_host = bin_dir.join(hosts::HOST_BINARY);
        let launcher = bin_dir.join(hosts::LAUNCHER_FILE);
        if copied_host.is_file() || launcher.is_file() {
            let src = host_source.ok_or_else(|| {
                format!(
                    "cannot refresh {}: helper binary not found next to passGUI",
                    hosts::HOST_BINARY
                )
            })?;
            hosts::stage_appimage_host(home, src, appimage)?;
            report.host_refreshed = true;
        }
    }

    // 2. Staged Flatpak relay for AppImage and .deb (only if already staged).
    if matches!(package, Package::AppImage | Package::Deb) {
        let staged_relay = flatpak::relay_dest_path(home);
        if staged_relay.is_file() {
            let src = relay_source.ok_or_else(|| {
                format!(
                    "cannot refresh {}: relay binary not found next to passGUI",
                    flatpak::RELAY_BINARY
                )
            })?;
            flatpak::stage_relay(home, src)?;
            report.relay_refreshed = true;
        }
    }

    // Record success ONLY after all applicable refreshes succeeded.
    state.helpers_refreshed = Some(desired);
    if let Some(sp) = state_path {
        state.save_to(sp)?;
    }

    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn make_fake_relay_script(path: &Path, body: &str) {
        fs::write(path, body).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn refresh_updates_only_installed_helpers_and_preserves_manifests_and_overrides() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let state_path = home.join("updates.json");

        // Create fake browser manifest and Flatpak override that must stay byte-identical.
        let chrome_manifest =
            home.join(".config/google-chrome/NativeMessagingHosts/io.github.passgui.json");
        fs::create_dir_all(chrome_manifest.parent().unwrap()).unwrap();
        let orig_manifest = b"{\"name\":\"io.github.passgui\",\"custom\":true}\n";
        fs::write(&chrome_manifest, orig_manifest).unwrap();

        let fp_override = home.join(".local/share/flatpak/overrides/com.google.Chrome");
        fs::create_dir_all(fp_override.parent().unwrap()).unwrap();
        let orig_override =
            b"[Context]\nfilesystems=xdg-run/passgui:ro;xdg-data/passgui/native-host:ro;\n";
        fs::write(&fp_override, orig_override).unwrap();

        // Source helpers inside new AppImage 0.4.2
        let src_dir = home.join("src_bin");
        fs::create_dir_all(&src_dir).unwrap();
        let new_host = src_dir.join("passgui-native-host");
        fs::write(&new_host, b"NEW-HOST-0.4.2").unwrap();
        fs::set_permissions(&new_host, fs::Permissions::from_mode(0o755)).unwrap();
        let new_relay = src_dir.join("passgui-native-relay");
        make_fake_relay_script(&new_relay, "#!/bin/sh\n# NEW-RELAY-0.4.2\nexit 0\n");

        let appimage = home.join("Applications/passGUI.AppImage");

        // Case 1: Nothing installed yet -> refresh creates nothing, records refreshed.
        let mut state = UpdateState::default();
        let rep = refresh_helpers_if_needed(
            Package::AppImage,
            Version::new(0, 4, 1),
            Some(&appimage),
            home,
            Some(&new_host),
            Some(&new_relay),
            &mut state,
            Some(&state_path),
        )
        .unwrap();
        assert!(!rep.host_refreshed);
        assert!(!rep.relay_refreshed);
        assert!(
            !hosts::appimage_bin_dir(home)
                .join(hosts::HOST_BINARY)
                .exists()
        );
        assert!(!flatpak::relay_dest_path(home).exists());

        // Case 2: Both host and relay installed with stale junk -> upgrade to 0.4.2 refreshes both.
        let bin_dir = hosts::appimage_bin_dir(home);
        fs::create_dir_all(&bin_dir).unwrap();
        fs::write(bin_dir.join(hosts::HOST_BINARY), b"JUNK-HOST").unwrap();
        fs::write(bin_dir.join(hosts::LAUNCHER_FILE), b"/old/path.AppImage").unwrap();

        let relay_dest = flatpak::relay_dest_path(home);
        fs::create_dir_all(relay_dest.parent().unwrap()).unwrap();
        fs::write(&relay_dest, b"JUNK-RELAY").unwrap();

        let rep = refresh_helpers_if_needed(
            Package::AppImage,
            Version::new(0, 4, 2),
            Some(&appimage),
            home,
            Some(&new_host),
            Some(&new_relay),
            &mut state,
            Some(&state_path),
        )
        .unwrap();
        assert!(rep.host_refreshed);
        assert!(rep.relay_refreshed);
        assert_eq!(
            fs::read(bin_dir.join(hosts::HOST_BINARY)).unwrap(),
            b"NEW-HOST-0.4.2"
        );
        assert_eq!(
            fs::read_to_string(bin_dir.join(hosts::LAUNCHER_FILE)).unwrap(),
            appimage.to_string_lossy()
        );
        assert!(
            fs::read_to_string(&relay_dest)
                .unwrap()
                .contains("NEW-RELAY-0.4.2")
        );

        // Browser manifest and Flatpak override are byte-identical.
        assert_eq!(fs::read(&chrome_manifest).unwrap(), orig_manifest);
        assert_eq!(fs::read(&fp_override).unwrap(), orig_override);

        // Running again at same version+path is skipped.
        let rep2 = refresh_helpers_if_needed(
            Package::AppImage,
            Version::new(0, 4, 2),
            Some(&appimage),
            home,
            Some(&new_host),
            Some(&new_relay),
            &mut state,
            Some(&state_path),
        )
        .unwrap();
        assert!(rep2.skipped_already_current);

        // Case 3: Failure leaves helpers_refreshed unchanged so next launch retries.
        let failing_relay = src_dir.join("bad-relay");
        make_fake_relay_script(&failing_relay, "#!/bin/sh\nexit 1\n");
        let err = refresh_helpers_if_needed(
            Package::AppImage,
            Version::new(0, 4, 3),
            Some(&appimage),
            home,
            Some(&new_host),
            Some(&failing_relay),
            &mut state,
            Some(&state_path),
        );
        assert!(err.is_err());
        assert_eq!(
            state.helpers_refreshed.as_ref().unwrap().version,
            Version::new(0, 4, 2)
        );
    }

    #[test]
    fn updates_dir_is_private_and_cleans_up_installed_debs() {
        let dir = tempfile::tempdir().unwrap();
        let updates = updates_download_dir(dir.path()).unwrap();
        let mode = fs::metadata(&updates).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);

        let old = updates.join("passgui_0.4.0_amd64.deb");
        let cur = updates.join("passgui_0.4.1_amd64.deb");
        let newer = updates.join("passgui_0.4.2_amd64.deb");
        let ext = updates.join("passgui-extension-chromium-0.4.2.zip");
        for p in [&old, &cur, &newer, &ext] {
            fs::write(p, b"data").unwrap();
        }

        cleanup_installed_debs(&updates, Version::new(0, 4, 1));
        assert!(!old.exists());
        assert!(!cur.exists());
        assert!(newer.exists());
        assert!(ext.exists());

        assert_eq!(
            apt_install_command(&newer),
            format!("sudo apt install {}", newer.display())
        );
    }
}
