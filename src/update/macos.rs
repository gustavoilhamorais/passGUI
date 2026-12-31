//! macOS `.app` bundle updater from a verified `.dmg`.
//!
//! **UNTESTED ON MACOS**: The macOS system-tool steps (`hdiutil`, `ditto`, `xattr`, `codesign`,
//! `plutil`) cannot be compiled or run on this Linux machine and have not been verified on Mac
//! hardware. Keep macOS DMGs out of the signed `update.json` manifest until someone completes the
//! end-to-end check on a real Mac (build, update, relaunch, Gatekeeper prompt, and Touch ID
//! through the new `passgui-pinentry`).
//!
//! The pure path validation rules and two-rename bundle swap/rollback logic are compiled and
//! unit-tested on Linux.

use crate::update::state::{PendingInstall, UpdateState};
use crate::update::version::Version;
use std::fs;
use std::path::{Component, Path, PathBuf};

pub const BUNDLE_ID: &str = "io.github.passgui";
pub const BUNDLE_NAME: &str = "passGUI.app";

/// Extracts the enclosing `*.app` bundle directory from an executable path
/// (`<dir>/passGUI.app/Contents/MacOS/passgui`).
pub fn find_app_bundle(exe: &Path) -> Result<PathBuf, String> {
    if !exe.is_absolute() {
        return Err(format!(
            "executable path must be absolute: {}",
            exe.display()
        ));
    }
    let macos_dir = exe
        .parent()
        .filter(|p| p.file_name().is_some_and(|n| n == "MacOS"))
        .ok_or_else(|| "executable is not inside Contents/MacOS".to_owned())?;
    let contents_dir = macos_dir
        .parent()
        .filter(|p| p.file_name().is_some_and(|n| n == "Contents"))
        .ok_or_else(|| "executable is not inside a .app/Contents/MacOS bundle".to_owned())?;
    let bundle = contents_dir
        .parent()
        .ok_or_else(|| "missing .app bundle root".to_owned())?;
    let valid_ext = bundle
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("app"));
    if !valid_ext {
        return Err(format!("{} is not a .app bundle", bundle.display()));
    }
    Ok(bundle.to_path_buf())
}

/// Pure path validation rules for a replaceable macOS `.app` bundle.
///
/// Refuses `/Volumes/` (mounted disk images), `AppTranslocation` (Gatekeeper translocated
/// read-only paths), and relative or non-`.app` paths.
pub fn validate_bundle_path(bundle: &Path) -> Result<(), String> {
    if !bundle.is_absolute() {
        return Err(format!(
            "app bundle path must be absolute: {}",
            bundle.display()
        ));
    }
    if !bundle
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("app"))
    {
        return Err(format!("{} is not a .app bundle", bundle.display()));
    }
    let mut comps = bundle.components();
    let _ = comps.next(); // RootDir
    if let Some(Component::Normal(first)) = comps.next()
        && first == "Volumes"
    {
        return Err(
            "Cannot update passGUI while running from a mounted disk image (/Volumes/). Copy \
             passGUI.app to /Applications first."
                .into(),
        );
    }
    if bundle.components().any(
        |c| matches!(c, Component::Normal(s) if s.to_string_lossy().contains("AppTranslocation")),
    ) {
        return Err(
            "Cannot update a Gatekeeper-translocated app (AppTranslocation). Move passGUI.app \
             to /Applications and relaunch."
                .into(),
        );
    }
    Ok(())
}

/// Checks that `bundle`'s parent directory exists and is writable by the current user.
pub fn check_bundle_parent_writable(bundle: &Path) -> Result<PathBuf, String> {
    validate_bundle_path(bundle)?;
    let parent = bundle
        .parent()
        .ok_or_else(|| format!("{} has no parent directory", bundle.display()))?;
    let meta =
        fs::metadata(parent).map_err(|e| format!("cannot inspect {}: {e}", parent.display()))?;
    if !meta.is_dir() {
        return Err(format!("{} is not a directory", parent.display()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o200 == 0 {
            return Err(format!(
                "Cannot update automatically: {} is not writable. Download the new DMG from the \
                 releases page.",
                parent.display()
            ));
        }
    }
    let probe = parent.join(format!(".passgui-write-probe.{}", std::process::id()));
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
            Ok(parent.to_path_buf())
        }
        Err(e) => Err(format!(
            "Cannot update automatically: {} is not writable ({e}).",
            parent.display()
        )),
    }
}

/// Replaces `target_bundle` directory with `staged_bundle` via two renames:
///   1. `target_bundle` -> `backup_bundle` (`<name>.previous`)
///   2. `staged_bundle` -> `target_bundle`
///
/// Unlike Linux AppImage replacement, directory replacement has a brief moment with no app at
/// `target_bundle`. If rename 2 fails, rename 1 is undone immediately; if the process is killed
/// between renames, launch recovery restores `backup_bundle`.
pub fn swap_bundle_dirs(
    target_bundle: &Path,
    staged_bundle: &Path,
    from_version: Version,
    to_version: Version,
    state: &mut UpdateState,
    state_path: Option<&Path>,
) -> Result<PendingInstall, String> {
    let mut backup_os = target_bundle.as_os_str().to_os_string();
    backup_os.push(".previous");
    let backup_bundle = PathBuf::from(backup_os);

    if backup_bundle.exists() {
        fs::remove_dir_all(&backup_bundle)
            .map_err(|e| format!("removing stale {}: {e}", backup_bundle.display()))?;
    }

    let pending = PendingInstall {
        from_version,
        to_version,
        target_path: target_bundle.to_path_buf(),
        staged_path: staged_bundle.to_path_buf(),
        backup_path: backup_bundle.clone(),
    };
    state.pending_install = Some(pending.clone());
    if let Some(sp) = state_path {
        state.save_to(sp)?;
    }

    if let Err(e) = fs::rename(target_bundle, &backup_bundle) {
        state.pending_install = None;
        if let Some(sp) = state_path {
            let _ = state.save_to(sp);
        }
        return Err(format!("moving current app aside: {e}"));
    }

    if let Err(e) = fs::rename(staged_bundle, target_bundle) {
        // Undo the first rename so the working app is back in place.
        let _ = fs::rename(&backup_bundle, target_bundle);
        state.pending_install = None;
        if let Some(sp) = state_path {
            let _ = state.save_to(sp);
        }
        return Err(format!("moving new app into place: {e}"));
    }

    Ok(pending)
}

/// UNTESTED ON MACOS: extracts, verifies, and swaps `passGUI.app` from a verified DMG while
/// preserving Gatekeeper's `com.apple.quarantine` extended attribute. Never removes quarantine
/// and never calls `spctl` to add exceptions.
#[cfg(target_os = "macos")]
pub fn install_verified_dmg(
    dmg_path: &Path,
    target_bundle: &Path,
    from_version: Version,
    to_version: Version,
    state: &mut UpdateState,
    state_path: Option<&Path>,
) -> Result<PendingInstall, String> {
    use std::process::Command;

    let parent = check_bundle_parent_writable(target_bundle)?;
    let quarantine = format!("0081;{:08x};passGUI;", crate::update::worker::now_unix());

    // Gatekeeper: mark the verified DMG with com.apple.quarantine BEFORE mounting.
    let q_status = Command::new("xattr")
        .args(["-w", "com.apple.quarantine", &quarantine])
        .arg(dmg_path)
        .status()
        .map_err(|e| format!("running xattr on DMG: {e}"))?;
    if !q_status.success() {
        return Err("failed to apply com.apple.quarantine to downloaded DMG".into());
    }

    let mount_dir = parent.join(format!(".passgui-dmg-mount.{}", std::process::id()));
    fs::create_dir_all(&mount_dir)
        .map_err(|e| format!("creating mount point {}: {e}", mount_dir.display()))?;

    let staged_bundle = parent.join(format!(".{BUNDLE_NAME}.staging.{}", std::process::id()));

    let attach = Command::new("hdiutil")
        .args(["attach", "-readonly", "-nobrowse", "-mountpoint"])
        .arg(&mount_dir)
        .arg(dmg_path)
        .status()
        .map_err(|e| format!("running hdiutil attach: {e}"))?;
    if !attach.success() {
        let _ = fs::remove_dir(&mount_dir);
        return Err("hdiutil attach failed".into());
    }

    let stage_result = (|| -> Result<(), String> {
        let src_app = mount_dir.join(BUNDLE_NAME);
        if !src_app.is_dir() {
            return Err(format!("DMG does not contain {BUNDLE_NAME}"));
        }
        let ditto = Command::new("ditto")
            .arg(&src_app)
            .arg(&staged_bundle)
            .status()
            .map_err(|e| format!("running ditto: {e}"))?;
        if !ditto.success() {
            return Err("ditto failed to copy passGUI.app".into());
        }

        // Verify Gatekeeper quarantine attribute propagated to the copied bundle.
        let has_q = Command::new("xattr")
            .args(["-p", "com.apple.quarantine"])
            .arg(&staged_bundle)
            .status()
            .map_err(|e| format!("checking quarantine attribute: {e}"))?;
        if !has_q.success() {
            return Err("copied passGUI.app is missing com.apple.quarantine".into());
        }

        // Verify code signature deeply and strictly (works for Developer ID and ad-hoc builds).
        let cs = Command::new("codesign")
            .args(["--verify", "--deep", "--strict"])
            .arg(&staged_bundle)
            .status()
            .map_err(|e| format!("running codesign --verify: {e}"))?;
        if !cs.success() {
            return Err("codesign --verify --deep --strict failed on new passGUI.app".into());
        }

        // Verify CFBundleIdentifier and CFBundleShortVersionString in Info.plist.
        let plist = staged_bundle.join("Contents/Info.plist");
        let read_key = |key: &str| -> Result<String, String> {
            let out = Command::new("plutil")
                .args(["-extract", key, "raw", "-o", "-"])
                .arg(&plist)
                .output()
                .map_err(|e| format!("reading {key} from Info.plist: {e}"))?;
            if !out.status.success() {
                return Err(format!("Info.plist missing {key}"));
            }
            Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
        };
        let bundle_id = read_key("CFBundleIdentifier")?;
        if bundle_id != BUNDLE_ID {
            return Err(format!(
                "unexpected CFBundleIdentifier {bundle_id:?} (expected {BUNDLE_ID:?})"
            ));
        }
        let bundle_ver = read_key("CFBundleShortVersionString")?;
        if bundle_ver != to_version.to_string() {
            return Err(format!(
                "unexpected CFBundleShortVersionString {bundle_ver:?} (expected {to_version})"
            ));
        }
        Ok(())
    })();

    // Always detach the DMG regardless of verification result.
    let _ = Command::new("hdiutil")
        .args(["detach", "-quiet"])
        .arg(&mount_dir)
        .status();
    let _ = fs::remove_dir(&mount_dir);

    if let Err(e) = stage_result {
        let _ = fs::remove_dir_all(&staged_bundle);
        return Err(e);
    }

    let swap = swap_bundle_dirs(
        target_bundle,
        &staged_bundle,
        from_version,
        to_version,
        state,
        state_path,
    );
    if swap.is_err() {
        let _ = fs::remove_dir_all(&staged_bundle);
    }
    swap
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_app_bundle_and_refuses_volumes_translocation_and_non_bundles() {
        assert_eq!(
            find_app_bundle(Path::new(
                "/Applications/passGUI.app/Contents/MacOS/passgui"
            ))
            .unwrap(),
            PathBuf::from("/Applications/passGUI.app")
        );
        assert!(find_app_bundle(Path::new("/usr/bin/passgui")).is_err());
        assert!(find_app_bundle(Path::new("passGUI.app/Contents/MacOS/passgui")).is_err());

        assert!(validate_bundle_path(Path::new("/Applications/passGUI.app")).is_ok());
        assert!(validate_bundle_path(Path::new("/Users/alice/Applications/passGUI.app")).is_ok());

        // Refuses /Volumes/
        assert!(
            validate_bundle_path(Path::new("/Volumes/passGUI/passGUI.app"))
                .unwrap_err()
                .contains("/Volumes/")
        );

        // Refuses AppTranslocation
        assert!(
            validate_bundle_path(Path::new(
                "/private/var/folders/aa/bb/T/AppTranslocation/12345/d/passGUI.app"
            ))
            .unwrap_err()
            .contains("AppTranslocation")
        );
    }

    #[cfg(unix)]
    #[test]
    fn checks_writable_parent_and_swaps_or_rolls_back_bundle_dirs() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let ro = dir.path().join("readonly");
        fs::create_dir(&ro).unwrap();
        fs::set_permissions(&ro, fs::Permissions::from_mode(0o555)).unwrap();
        assert!(check_bundle_parent_writable(&ro.join("passGUI.app")).is_err());
        fs::set_permissions(&ro, fs::Permissions::from_mode(0o755)).unwrap();

        let target = dir.path().join("passGUI.app");
        let staged = dir.path().join(".passGUI.app.staging");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("ver"), b"0.4.1").unwrap();
        fs::create_dir(&staged).unwrap();
        fs::write(staged.join("ver"), b"0.4.2").unwrap();

        let state_path = dir.path().join("updates.json");
        let mut state = UpdateState::default();

        // Rollback when staged is missing (second rename fails -> first rename undone!)
        let missing_staged = dir.path().join(".passGUI.app.missing");
        assert!(
            swap_bundle_dirs(
                &target,
                &missing_staged,
                Version::new(0, 4, 1),
                Version::new(0, 4, 2),
                &mut state,
                Some(&state_path),
            )
            .is_err()
        );
        assert_eq!(
            fs::read(target.join("ver")).unwrap(),
            b"0.4.1",
            "original bundle must be restored when second rename fails"
        );
        assert!(state.pending_install.is_none());

        // Clean swap
        let pending = swap_bundle_dirs(
            &target,
            &staged,
            Version::new(0, 4, 1),
            Version::new(0, 4, 2),
            &mut state,
            Some(&state_path),
        )
        .unwrap();
        assert_eq!(fs::read(target.join("ver")).unwrap(), b"0.4.2");
        assert_eq!(fs::read(pending.backup_path.join("ver")).unwrap(), b"0.4.1");
    }
}
