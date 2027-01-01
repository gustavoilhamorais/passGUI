//! Safe, atomic AppImage replacement and post-launch confirmation/recovery.
//!
//! Never uses `unsafe`, never elevates, never touches `/usr` or the password store.

use crate::update::package::{APPIMAGE_MAGIC, APPIMAGE_MAGIC_OFFSET, own_appimage_checked};
use crate::update::state::{PendingInstall, UpdateState};
use crate::update::version::Version;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// Recorded filesystem identity of the running AppImage at launch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileIdentity {
    #[cfg(unix)]
    pub dev: u64,
    #[cfg(unix)]
    pub ino: u64,
    pub size: u64,
    #[cfg(unix)]
    pub mtime: i64,
    #[cfg(unix)]
    pub mtime_nsec: i64,
    #[cfg(unix)]
    pub mode: u32,
}

/// Verified AppImage location and launch-time identity captured at startup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchedAppImage {
    pub path: PathBuf,
    pub identity: FileIdentity,
}

impl LaunchedAppImage {
    /// Captures the verified AppImage path and filesystem identity at launch.
    pub fn capture() -> Result<Self, String> {
        let path = own_appimage_checked()?;
        Self::from_path(path)
    }

    /// Captures filesystem identity for an already-validated AppImage path (used in tests and
    /// [`Self::capture`]).
    pub fn from_path(path: PathBuf) -> Result<Self, String> {
        let meta = fs::symlink_metadata(&path)
            .map_err(|e| format!("cannot inspect {}: {e}", path.display()))?;
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            return Err(format!(
                "{} must be a regular file (not a symlink)",
                path.display()
            ));
        }
        Ok(Self {
            path,
            identity: identity_from_meta(&meta),
        })
    }

    /// Synthetic launch identity for demo scenes (`--snap`) and UI layout tests.
    pub fn demo() -> Self {
        Self {
            path: PathBuf::from("/home/demo/Applications/passGUI.AppImage"),
            identity: FileIdentity {
                #[cfg(unix)]
                dev: 0,
                #[cfg(unix)]
                ino: 0,
                size: 16_000_000,
                #[cfg(unix)]
                mtime: 1_800_000_000,
                #[cfg(unix)]
                mtime_nsec: 0,
                #[cfg(unix)]
                mode: 0o755,
            },
        }
    }

    pub fn parent_dir(&self) -> Result<&Path, String> {
        self.path
            .parent()
            .ok_or_else(|| format!("{} has no parent directory", self.path.display()))
    }

    pub fn file_name_str(&self) -> Result<String, String> {
        self.path
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_owned)
            .ok_or_else(|| format!("invalid AppImage file name: {}", self.path.display()))
    }

    pub fn backup_path(&self) -> PathBuf {
        let mut os = self.path.as_os_str().to_os_string();
        os.push(".previous");
        PathBuf::from(os)
    }
}

fn identity_from_meta(meta: &fs::Metadata) -> FileIdentity {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        FileIdentity {
            dev: meta.dev(),
            ino: meta.ino(),
            size: meta.len(),
            mtime: meta.mtime(),
            mtime_nsec: meta.mtime_nsec(),
            mode: meta.mode() & 0o777,
        }
    }
    #[cfg(not(unix))]
    {
        FileIdentity { size: meta.len() }
    }
}

/// Checks that `dir` is owned by `expected_uid`, writable by its owner, and not writable by
/// others (mode `& 0o002 == 0`).
pub fn check_install_dir(dir: &Path, expected_uid: Option<u32>) -> Result<(), String> {
    let meta = fs::metadata(dir).map_err(|e| format!("cannot inspect {}: {e}", dir.display()))?;
    if !meta.is_dir() {
        return Err(format!("{} is not a directory", dir.display()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let Some(uid) = expected_uid
            && meta.uid() != uid
        {
            return Err(format!(
                "Cannot update automatically: {} is not owned by you. Download the new version \
                 from the releases page.",
                dir.display()
            ));
        }
        let mode = meta.mode();
        if mode & 0o002 != 0 {
            return Err(format!(
                "Cannot update automatically: {} is writable by other users. Move the AppImage \
                 to a private directory (such as ~/Applications) or download from the releases page.",
                dir.display()
            ));
        }
        if mode & 0o200 == 0 {
            return Err(format!(
                "Cannot update automatically: {} is read-only. Download the new version from the \
                 releases page.",
                dir.display()
            ));
        }
    }
    // Also verify write access by probing a hidden temp file and deleting it immediately.
    let probe = dir.join(format!(".passgui-write-probe.{}", std::process::id()));
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
            Ok(())
        }
        Err(e) => Err(format!(
            "Cannot update automatically: {} is not writable ({e}). Download the new version from \
             the releases page.",
            dir.display()
        )),
    }
}

/// Checks that `launched.path` is still an un-replaced regular file matching launch identity.
pub fn verify_destination_unchanged(
    launched: &LaunchedAppImage,
    expected_uid: Option<u32>,
) -> Result<(), String> {
    let meta = fs::symlink_metadata(&launched.path).map_err(|e| {
        format!(
            "AppImage {} is no longer accessible ({e}); aborting update.",
            launched.path.display()
        )
    })?;
    if meta.file_type().is_symlink() {
        return Err(format!(
            "AppImage {} became a symlink since launch; aborting update.",
            launched.path.display()
        ));
    }
    if !meta.file_type().is_file() {
        return Err(format!(
            "AppImage {} is no longer a regular file; aborting update.",
            launched.path.display()
        ));
    }
    #[cfg(unix)]
    if let Some(uid) = expected_uid {
        use std::os::unix::fs::MetadataExt;
        if meta.uid() != uid {
            return Err(format!(
                "AppImage {} ownership changed since launch; aborting update.",
                launched.path.display()
            ));
        }
    }
    let current = identity_from_meta(&meta);
    if current != launched.identity {
        return Err(format!(
            "AppImage {} changed on disk since launch; aborting update without overwriting it.",
            launched.path.display()
        ));
    }
    Ok(())
}

/// Steps 4–7 of the AppImage install sequence (for test fault injection).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwapStep {
    /// Step 4: re-hash staged file through open handle, verify AppImage magic, chmod +x, sync.
    VerifyAndSyncStaged,
    /// Step 5: write `pending_install` to `updates.json`, synced.
    RecordPending,
    /// Step 6: hard-link (or copy fallback) original image to `<name>.previous` and verify identity.
    BackupOriginal,
    /// Step 7: atomically `rename` staged file over `$APPIMAGE` and sync parent directory.
    RenameAndSyncDir,
}

/// Parameters for executing steps 4–7 of an AppImage update.
pub struct SwapPlan<'a> {
    pub launched: &'a LaunchedAppImage,
    pub staged_path: &'a Path,
    pub expected_size: u64,
    pub expected_sha256: [u8; 32],
    pub from_version: Version,
    pub to_version: Version,
    pub state_path: Option<&'a Path>,
    pub state: &'a mut UpdateState,
    pub expected_uid: Option<u32>,
}

/// Executes steps 4–7 atomically, rolling back staged file, backup link, and pending record on
/// any failure before step 7 succeeds.
pub fn execute_appimage_swap(plan: SwapPlan<'_>) -> Result<PendingInstall, String> {
    execute_appimage_swap_with_hook(plan, |_| Ok(()))
}

/// Same as [`execute_appimage_swap`], calling `before_step` before each step (used by unit tests
/// to inject failures and simulated crashes at every step).
pub fn execute_appimage_swap_with_hook(
    plan: SwapPlan<'_>,
    mut before_step: impl FnMut(SwapStep) -> Result<(), String>,
) -> Result<PendingInstall, String> {
    let dir = plan.launched.parent_dir()?;
    check_install_dir(dir, plan.expected_uid)?;
    verify_destination_unchanged(plan.launched, plan.expected_uid)?;

    let backup_path = plan.launched.backup_path();
    let pending = PendingInstall {
        from_version: plan.from_version,
        to_version: plan.to_version,
        target_path: plan.launched.path.clone(),
        staged_path: plan.staged_path.to_path_buf(),
        backup_path: backup_path.clone(),
    };

    let mut recorded_pending = false;
    let mut created_backup = false;

    let res = (|| -> Result<(), String> {
        // Step 4: re-verify hash + magic through the open handle, chmod executable, sync_all.
        before_step(SwapStep::VerifyAndSyncStaged)?;
        verify_and_prepare_staged(
            plan.staged_path,
            plan.expected_size,
            plan.expected_sha256,
            #[cfg(unix)]
            plan.launched.identity.mode,
        )?;

        // Step 5: persist pending_install in updates.json (synced).
        before_step(SwapStep::RecordPending)?;
        plan.state.pending_install = Some(pending.clone());
        if let Some(state_path) = plan.state_path {
            plan.state.save_to(state_path)?;
        }
        recorded_pending = true;

        // Step 6: preserve original as `<name>.previous` (hard link, or copy+sync fallback).
        before_step(SwapStep::BackupOriginal)?;
        verify_destination_unchanged(plan.launched, plan.expected_uid)?;
        let linked = create_backup(&plan.launched.path, &backup_path)?;
        created_backup = true;

        // Confirm original AND backup still match launch identity.
        verify_destination_unchanged(plan.launched, plan.expected_uid)?;
        verify_backup_matches(&backup_path, plan.launched, linked)?;

        // Step 7: atomic rename + directory sync.
        before_step(SwapStep::RenameAndSyncDir)?;
        verify_destination_unchanged(plan.launched, plan.expected_uid)?;
        fs::rename(plan.staged_path, &plan.launched.path)
            .map_err(|e| format!("failed to replace {}: {e}", plan.launched.path.display()))?;
        if let Ok(d) = File::open(dir) {
            let _ = d.sync_all();
        }
        Ok(())
    })();

    if let Err(err) = res {
        let _ = fs::remove_file(plan.staged_path);
        if created_backup {
            let _ = fs::remove_file(&backup_path);
        }
        if recorded_pending {
            plan.state.pending_install = None;
            if let Some(state_path) = plan.state_path {
                let _ = plan.state.save_to(state_path);
            }
        }
        return Err(err);
    }

    Ok(pending)
}

fn verify_and_prepare_staged(
    staged_path: &Path,
    expected_size: u64,
    expected_sha256: [u8; 32],
    #[cfg(unix)] original_mode: u32,
) -> Result<(), String> {
    let meta = fs::symlink_metadata(staged_path)
        .map_err(|e| format!("staged file {} missing: {e}", staged_path.display()))?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err("staged update file is not a regular file".into());
    }

    let mut file = File::open(staged_path)
        .map_err(|e| format!("cannot open staged file {}: {e}", staged_path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 32 * 1024];
    let mut total: u64 = 0;
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("reading staged file: {e}"))?;
        if n == 0 {
            break;
        }
        total = total.saturating_add(n as u64);
        if total > expected_size {
            return Err("staged file grew past expected size".into());
        }
        hasher.update(&buf[..n]);
    }
    if total != expected_size {
        return Err(format!(
            "staged file size ({total}) does not match expected ({expected_size})"
        ));
    }
    let digest: [u8; 32] = hasher.finalize().into();
    if digest != expected_sha256 {
        return Err("staged file SHA-256 changed before install".into());
    }

    // Verify Type 2 AppImage magic through the same open file handle.
    file.seek(SeekFrom::Start(APPIMAGE_MAGIC_OFFSET))
        .map_err(|e| format!("seeking staged file: {e}"))?;
    let mut magic = [0u8; 3];
    file.read_exact(&mut magic)
        .map_err(|_| "staged file is not a valid Type 2 AppImage".to_owned())?;
    if &magic != APPIMAGE_MAGIC {
        return Err("staged file is missing Type 2 AppImage magic".into());
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Keep the original image's non-world-writable mode, ensuring user rwx.
        let mode = (original_mode & 0o775) | 0o700;
        file.set_permissions(fs::Permissions::from_mode(mode))
            .map_err(|e| format!("making staged file executable: {e}"))?;
    }
    file.sync_all()
        .map_err(|e| format!("syncing staged file: {e}"))?;
    Ok(())
}

/// Hard-links `original` to `backup`, falling back to copy+sync+rename when hard links aren't
/// supported by the filesystem. Returns `true` if a hard link was created, `false` if copied.
fn create_backup(original: &Path, backup: &Path) -> Result<bool, String> {
    if backup.exists() || fs::symlink_metadata(backup).is_ok() {
        fs::remove_file(backup)
            .map_err(|e| format!("removing stale backup {}: {e}", backup.display()))?;
    }
    match fs::hard_link(original, backup) {
        Ok(()) => Ok(true),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::Unsupported | io::ErrorKind::PermissionDenied
            ) || e.raw_os_error() == Some(1) // EPERM on filesystems without hard links (e.g. vfat)
                || e.raw_os_error() == Some(95) // EOPNOTSUPP
        =>
        {
            let tmp = backup.with_extension(format!("previous.tmp.{}", std::process::id()));
            if let Err(ce) = (|| -> io::Result<()> {
                fs::copy(original, &tmp)?;
                let f = File::open(&tmp)?;
                f.sync_all()?;
                drop(f);
                fs::rename(&tmp, backup)?;
                Ok(())
            })() {
                let _ = fs::remove_file(&tmp);
                return Err(format!(
                    "backing up {} to {}: {ce}",
                    original.display(),
                    backup.display()
                ));
            }
            Ok(false)
        }
        Err(e) => Err(format!(
            "linking backup {} -> {}: {e}",
            original.display(),
            backup.display()
        )),
    }
}

fn verify_backup_matches(
    backup: &Path,
    launched: &LaunchedAppImage,
    hard_linked: bool,
) -> Result<(), String> {
    let meta = fs::symlink_metadata(backup)
        .map_err(|e| format!("inspecting backup {}: {e}", backup.display()))?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err("backup file is not a regular file".into());
    }
    let id = identity_from_meta(&meta);
    if hard_linked {
        if id != launched.identity {
            return Err("backup hard link does not match original AppImage identity".into());
        }
    } else if id.size != launched.identity.size {
        return Err("backup copy size does not match original AppImage".into());
    }
    Ok(())
}

/// Result of post-launch update confirmation / crash recovery.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecoveryOutcome {
    /// No pending install was recorded.
    None,
    /// Running the new version from the target path: `.previous` removed and record cleared.
    Confirmed { version: Version },
    /// Still running the old version (or another version): leftovers removed and record cleared.
    Interrupted { from: Version, to: Version },
}

/// Returns `Ok(true)` if `a` and `b` are hard links to the same inode or have identical bytes,
/// and `Ok(false)` if they are distinct files with differing content.
fn files_identical_or_same(a: &Path, b: &Path) -> io::Result<bool> {
    let ma = fs::symlink_metadata(a)?;
    let mb = fs::symlink_metadata(b)?;
    if !ma.file_type().is_file() || !mb.file_type().is_file() {
        return Ok(false);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if ma.dev() == mb.dev() && ma.ino() == mb.ino() {
            return Ok(true);
        }
    }
    if ma.len() != mb.len() {
        return Ok(false);
    }
    let mut fa = File::open(a)?;
    let mut fb = File::open(b)?;
    let mut ba = [0u8; 64 * 1024];
    let mut bb = [0u8; 64 * 1024];
    loop {
        let na = fa.read(&mut ba)?;
        if na == 0 {
            return Ok(true);
        }
        let mut read_b = 0;
        while read_b < na {
            let nb = fb.read(&mut bb[read_b..na])?;
            if nb == 0 {
                return Ok(false);
            }
            read_b += nb;
        }
        if ba[..na] != bb[..na] {
            return Ok(false);
        }
    }
}

/// Runs once on launch (after the IPC socket is listening and the first tick runs).
///
/// - Cleans up stale `.staging.*` files in `running_path`'s directory (e.g. after `kill -9`
///   during a download).
/// - If `state.pending_install` is set:
///   - Running `to_version` from `target_path`: deletes `.previous` and any leftover staged file,
///     clears `pending_install`, and saves `updates.json`.
///   - If the swap already happened (`target_path` and `backup_path` both exist and differ) and
///     this launch is NOT `to_version` from `target_path` (e.g. running `.previous` directly or a
///     `.deb`/source build sharing the config dir): keeps both `backup_path` and `pending_install`
///     intact and returns `RecoveryOutcome::None` so the way back is preserved and a later
///     successful launch of the new version still confirms and cleans up.
///   - If the swap did NOT happen (`target_path` missing while `backup_path` exists, or
///     `target_path` and `backup_path` are the same file / identical bytes, or `backup_path` was
///     never created): restores `backup_path` if `target_path` is missing, removes staged and
///     backup leftovers, clears `pending_install`, saves `updates.json`, and returns
///     `RecoveryOutcome::Interrupted` when running `from_version`.
/// - Idempotent: running it again returns `RecoveryOutcome::None`.
pub fn confirm_or_recover_launch(
    running_version: Version,
    running_path: Option<&Path>,
    state: &mut UpdateState,
    state_path: Option<&Path>,
) -> Result<RecoveryOutcome, String> {
    if let Some(path) = running_path {
        cleanup_stale_staged_files(path);
    }

    let Some(pending) = state.pending_install.clone() else {
        return Ok(RecoveryOutcome::None);
    };

    cleanup_stale_staged_files(&pending.target_path);

    let same_path = running_path.is_some_and(|p| p == pending.target_path);
    if running_version == pending.to_version && same_path {
        let _ = fs::remove_file(&pending.backup_path);
        let _ = fs::remove_file(&pending.staged_path);
        state.pending_install = None;
        if let Some(sp) = state_path {
            state.save_to(sp)?;
        }
        return Ok(RecoveryOutcome::Confirmed {
            version: pending.to_version,
        });
    }

    let target_exists = fs::symlink_metadata(&pending.target_path).is_ok();
    let backup_exists = fs::symlink_metadata(&pending.backup_path).is_ok();

    if target_exists && backup_exists {
        // Keep the backup and pending record if the swap already replaced target_path with a
        // different image (or if we cannot prove they are identical). Only remove backup_path
        // when target_path and backup_path are the same file or identical bytes.
        let swap_not_done =
            files_identical_or_same(&pending.target_path, &pending.backup_path).unwrap_or(false);
        if !swap_not_done {
            return Ok(RecoveryOutcome::None);
        }
    }

    // Swap did not happen (or target_path is missing with backup available): recover leftovers.
    if !target_exists && backup_exists {
        let _ = fs::rename(&pending.backup_path, &pending.target_path);
        if let Some(parent) = pending.target_path.parent()
            && let Ok(d) = File::open(parent)
        {
            let _ = d.sync_all();
        }
    }
    let _ = fs::remove_file(&pending.staged_path);
    if fs::symlink_metadata(&pending.target_path).is_ok() {
        let _ = fs::remove_file(&pending.backup_path);
    }
    state.pending_install = None;
    if let Some(sp) = state_path {
        state.save_to(sp)?;
    }

    if running_version == pending.from_version {
        Ok(RecoveryOutcome::Interrupted {
            from: pending.from_version,
            to: pending.to_version,
        })
    } else {
        Ok(RecoveryOutcome::None)
    }
}

/// Removes stale `.<appimage-filename>.staging.*` files in `target_path`'s directory.
pub fn cleanup_stale_staged_files(target_path: &Path) {
    let Some(parent) = target_path.parent() else {
        return;
    };
    let Some(name) = target_path.file_name().and_then(|n| n.to_str()) else {
        return;
    };
    let prefix = format!(".{name}.staging.");
    let Ok(entries) = fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        let fname = entry.file_name();
        if let Some(s) = fname.to_str()
            && s.starts_with(&prefix)
            && entry.file_type().is_ok_and(|t| t.is_file())
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::package::current_uid;

    fn fake_image(tag: &[u8]) -> Vec<u8> {
        let mut b = vec![0x7f, b'E', b'L', b'F', 2, 1, 1, 0];
        b.extend_from_slice(APPIMAGE_MAGIC);
        b.extend_from_slice(tag);
        b
    }

    fn sha256(bytes: &[u8]) -> [u8; 32] {
        Sha256::digest(bytes).into()
    }

    fn setup_pair() -> (
        tempfile::TempDir,
        LaunchedAppImage,
        PathBuf,
        Vec<u8>,
        Vec<u8>,
    ) {
        let dir = tempfile::tempdir().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
        }
        let orig_bytes = fake_image(b"version-0.4.1-original");
        let new_bytes = fake_image(b"version-0.4.2-updated-payload");

        let img = dir.path().join("passGUI.AppImage");
        fs::write(&img, &orig_bytes).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&img, fs::Permissions::from_mode(0o750)).unwrap();
        }
        let launched = LaunchedAppImage::from_path(img).unwrap();

        let staged = dir.path().join(".passGUI.AppImage.staging.1.0");
        fs::write(&staged, &new_bytes).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&staged, fs::Permissions::from_mode(0o600)).unwrap();
        }

        (dir, launched, staged, orig_bytes, new_bytes)
    }

    #[test]
    fn clean_swap_replaces_image_keeps_backup_and_preserves_mode() {
        let (dir, launched, staged, orig_bytes, new_bytes) = setup_pair();
        let state_path = dir.path().join("updates.json");
        let mut state = UpdateState::default();
        let uid = current_uid().ok();

        let pending = execute_appimage_swap(SwapPlan {
            launched: &launched,
            staged_path: &staged,
            expected_size: new_bytes.len() as u64,
            expected_sha256: sha256(&new_bytes),
            from_version: Version::new(0, 4, 1),
            to_version: Version::new(0, 4, 2),
            state_path: Some(&state_path),
            state: &mut state,
            expected_uid: uid,
        })
        .unwrap();

        assert_eq!(fs::read(&launched.path).unwrap(), new_bytes);
        assert_eq!(fs::read(&pending.backup_path).unwrap(), orig_bytes);
        assert!(!staged.exists());
        assert_eq!(
            UpdateState::load_from(&state_path).unwrap().pending_install,
            Some(pending.clone())
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&launched.path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o750, "original executable mode should be preserved");
        }

        // Next launch as 0.4.2 confirms and cleans up .previous
        let outcome = confirm_or_recover_launch(
            Version::new(0, 4, 2),
            Some(&launched.path),
            &mut state,
            Some(&state_path),
        )
        .unwrap();
        assert_eq!(
            outcome,
            RecoveryOutcome::Confirmed {
                version: Version::new(0, 4, 2)
            }
        );
        assert!(!pending.backup_path.exists());
        assert!(state.pending_install.is_none());

        // Idempotent second call
        assert_eq!(
            confirm_or_recover_launch(
                Version::new(0, 4, 2),
                Some(&launched.path),
                &mut state,
                Some(&state_path),
            )
            .unwrap(),
            RecoveryOutcome::None
        );
    }

    #[test]
    fn failure_injected_at_every_step_leaves_original_identical_with_no_leftovers() {
        for fail_at in [
            SwapStep::VerifyAndSyncStaged,
            SwapStep::RecordPending,
            SwapStep::BackupOriginal,
            SwapStep::RenameAndSyncDir,
        ] {
            let (dir, launched, staged, orig_bytes, new_bytes) = setup_pair();
            let state_path = dir.path().join("updates.json");
            let mut state = UpdateState::default();
            let uid = current_uid().ok();

            let err = execute_appimage_swap_with_hook(
                SwapPlan {
                    launched: &launched,
                    staged_path: &staged,
                    expected_size: new_bytes.len() as u64,
                    expected_sha256: sha256(&new_bytes),
                    from_version: Version::new(0, 4, 1),
                    to_version: Version::new(0, 4, 2),
                    state_path: Some(&state_path),
                    state: &mut state,
                    expected_uid: uid,
                },
                |step| {
                    if step == fail_at {
                        Err(format!("injected failure at {step:?}"))
                    } else {
                        Ok(())
                    }
                },
            )
            .unwrap_err();
            assert!(err.contains("injected failure"));
            assert_eq!(
                fs::read(&launched.path).unwrap(),
                orig_bytes,
                "original must remain byte-identical after failure at {fail_at:?}"
            );
            assert!(
                !staged.exists(),
                "staged file must be removed after failure at {fail_at:?}"
            );
            assert!(
                !launched.backup_path().exists(),
                "backup must be removed after failure at {fail_at:?}"
            );
            assert!(state.pending_install.is_none());
            assert!(
                UpdateState::load_from(&state_path)
                    .unwrap()
                    .pending_install
                    .is_none()
            );
        }
    }

    #[test]
    fn simulated_crash_after_each_step_recovers_cleanly_and_is_idempotent() {
        // Crash after Step 5 (pending recorded, staged still there, no backup yet)
        // Crash after Step 6 (pending recorded, staged + backup exist, target still old)
        // Crash after Step 7 (swap done, running new version cleans .previous)
        for crash_after in [
            SwapStep::VerifyAndSyncStaged,
            SwapStep::RecordPending,
            SwapStep::BackupOriginal,
            SwapStep::RenameAndSyncDir,
        ] {
            let (dir, launched, staged, orig_bytes, new_bytes) = setup_pair();
            let state_path = dir.path().join("updates.json");
            let mut state = UpdateState::default();
            let backup = launched.backup_path();

            // Simulate state on disk at the exact crash point without rollback
            if matches!(
                crash_after,
                SwapStep::RecordPending | SwapStep::BackupOriginal | SwapStep::RenameAndSyncDir
            ) {
                state.pending_install = Some(PendingInstall {
                    from_version: Version::new(0, 4, 1),
                    to_version: Version::new(0, 4, 2),
                    target_path: launched.path.clone(),
                    staged_path: staged.clone(),
                    backup_path: backup.clone(),
                });
                state.save_to(&state_path).unwrap();
            }
            if matches!(
                crash_after,
                SwapStep::BackupOriginal | SwapStep::RenameAndSyncDir
            ) {
                fs::hard_link(&launched.path, &backup).unwrap();
            }
            if crash_after == SwapStep::RenameAndSyncDir {
                fs::rename(&staged, &launched.path).unwrap();
            }

            let mut loaded = UpdateState::load_from(&state_path).unwrap();
            let running = if crash_after == SwapStep::RenameAndSyncDir {
                Version::new(0, 4, 2)
            } else {
                Version::new(0, 4, 1)
            };

            let outcome = confirm_or_recover_launch(
                running,
                Some(&launched.path),
                &mut loaded,
                Some(&state_path),
            )
            .unwrap();

            if crash_after == SwapStep::RenameAndSyncDir {
                assert_eq!(
                    outcome,
                    RecoveryOutcome::Confirmed {
                        version: Version::new(0, 4, 2)
                    }
                );
                assert_eq!(fs::read(&launched.path).unwrap(), new_bytes);
            } else if crash_after == SwapStep::VerifyAndSyncStaged {
                assert_eq!(outcome, RecoveryOutcome::None);
                assert_eq!(fs::read(&launched.path).unwrap(), orig_bytes);
            } else {
                assert_eq!(
                    outcome,
                    RecoveryOutcome::Interrupted {
                        from: Version::new(0, 4, 1),
                        to: Version::new(0, 4, 2),
                    }
                );
                assert_eq!(fs::read(&launched.path).unwrap(), orig_bytes);
            }
            assert!(!staged.exists(), "staged leftover must be cleaned");
            assert!(!backup.exists(), "backup leftover must be cleaned");
            assert!(loaded.pending_install.is_none());

            // Idempotent
            assert_eq!(
                confirm_or_recover_launch(
                    running,
                    Some(&launched.path),
                    &mut loaded,
                    Some(&state_path),
                )
                .unwrap(),
                RecoveryOutcome::None
            );
        }
    }

    #[test]
    fn refuses_replaced_removed_or_symlinked_destination() {
        let uid = current_uid().ok();

        // Replaced by hand after launch
        let (dir, launched, staged, _orig, new_bytes) = setup_pair();
        let manual = fake_image(b"manually-replaced-by-user-longer");
        fs::write(&launched.path, &manual).unwrap();
        let mut state = UpdateState::default();
        assert!(
            execute_appimage_swap(SwapPlan {
                launched: &launched,
                staged_path: &staged,
                expected_size: new_bytes.len() as u64,
                expected_sha256: sha256(&new_bytes),
                from_version: Version::new(0, 4, 1),
                to_version: Version::new(0, 4, 2),
                state_path: None,
                state: &mut state,
                expected_uid: uid,
            })
            .is_err()
        );
        assert_eq!(
            fs::read(&launched.path).unwrap(),
            manual,
            "manual replacement must be left untouched"
        );
        drop(dir);

        // Removed after launch
        let (_dir, launched, _staged, _orig, _new) = setup_pair();
        fs::remove_file(&launched.path).unwrap();
        assert!(verify_destination_unchanged(&launched, uid).is_err());

        // Turned into a symlink after launch
        #[cfg(unix)]
        {
            let (dir, launched, _staged, orig, _new) = setup_pair();
            let other = dir.path().join("other.AppImage");
            fs::write(&other, orig).unwrap();
            fs::remove_file(&launched.path).unwrap();
            std::os::unix::fs::symlink(&other, &launched.path).unwrap();
            assert!(verify_destination_unchanged(&launched, uid).is_err());
        }
    }

    #[cfg(unix)]
    #[test]
    fn refuses_read_only_and_world_writable_directories() {
        use std::os::unix::fs::PermissionsExt;
        let uid = current_uid().ok();

        // Read-only directory
        let ro_dir = tempfile::tempdir().unwrap();
        fs::set_permissions(ro_dir.path(), fs::Permissions::from_mode(0o555)).unwrap();
        let err = check_install_dir(ro_dir.path(), uid).unwrap_err();
        assert!(
            err.to_ascii_lowercase().contains("read-only")
                || err.to_ascii_lowercase().contains("not writable"),
            "unexpected error: {err}"
        );
        // Restore permissions so tempdir cleans up
        fs::set_permissions(ro_dir.path(), fs::Permissions::from_mode(0o755)).unwrap();

        // World-writable directory
        let ww_dir = tempfile::tempdir().unwrap();
        fs::set_permissions(ww_dir.path(), fs::Permissions::from_mode(0o777)).unwrap();
        let err = check_install_dir(ww_dir.path(), uid).unwrap_err();
        assert!(
            err.contains("writable by other users"),
            "unexpected error: {err}"
        );
        fs::set_permissions(ww_dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn post_swap_launch_of_previous_or_other_build_preserves_backup_and_pending_record() {
        let (dir, launched, staged, orig_bytes, new_bytes) = setup_pair();
        let state_path = dir.path().join("updates.json");
        let mut state = UpdateState::default();
        let uid = current_uid().ok();

        let pending = execute_appimage_swap(SwapPlan {
            launched: &launched,
            staged_path: &staged,
            expected_size: new_bytes.len() as u64,
            expected_sha256: sha256(&new_bytes),
            from_version: Version::new(0, 4, 1),
            to_version: Version::new(0, 4, 2),
            state_path: Some(&state_path),
            state: &mut state,
            expected_uid: uid,
        })
        .unwrap();

        // Case A: User launches passGUI.AppImage.previous directly (0.4.1) because 0.4.2 failed
        // to start. Backup and pending_install must both be kept, and nothing reported interrupted.
        let mut loaded = UpdateState::load_from(&state_path).unwrap();
        let outcome = confirm_or_recover_launch(
            Version::new(0, 4, 1),
            Some(&pending.backup_path),
            &mut loaded,
            Some(&state_path),
        )
        .unwrap();
        assert_eq!(outcome, RecoveryOutcome::None);
        assert_eq!(fs::read(&pending.backup_path).unwrap(), orig_bytes);
        assert_eq!(fs::read(&launched.path).unwrap(), new_bytes);
        assert_eq!(loaded.pending_install, Some(pending.clone()));
        assert_eq!(
            UpdateState::load_from(&state_path).unwrap().pending_install,
            Some(pending.clone())
        );

        // Case B: User launches a .deb/source build (running_path = None) sharing config_dir.
        let outcome =
            confirm_or_recover_launch(Version::new(0, 4, 1), None, &mut loaded, Some(&state_path))
                .unwrap();
        assert_eq!(outcome, RecoveryOutcome::None);
        assert_eq!(fs::read(&pending.backup_path).unwrap(), orig_bytes);
        assert_eq!(loaded.pending_install, Some(pending.clone()));
        assert_eq!(
            UpdateState::load_from(&state_path).unwrap().pending_install,
            Some(pending.clone())
        );

        // Later, a successful launch of 0.4.2 from target_path still confirms and cleans up.
        let outcome = confirm_or_recover_launch(
            Version::new(0, 4, 2),
            Some(&launched.path),
            &mut loaded,
            Some(&state_path),
        )
        .unwrap();
        assert_eq!(
            outcome,
            RecoveryOutcome::Confirmed {
                version: Version::new(0, 4, 2)
            }
        );
        assert!(!pending.backup_path.exists());
        assert!(loaded.pending_install.is_none());
        assert!(
            UpdateState::load_from(&state_path)
                .unwrap()
                .pending_install
                .is_none()
        );
    }

    #[test]
    fn post_swap_same_size_different_bytes_preserved_while_copied_identical_backup_recovers() {
        let dir = tempfile::tempdir().unwrap();
        let state_path = dir.path().join("updates.json");
        let target = dir.path().join("passGUI.AppImage");
        let backup = dir.path().join("passGUI.AppImage.previous");
        let staged = dir.path().join(".passGUI.AppImage.staging.1.0");

        let old_same_len = fake_image(b"version-0.4.1-AAAAAA");
        let new_same_len = fake_image(b"version-0.4.2-BBBBBB");
        assert_eq!(old_same_len.len(), new_same_len.len());

        // 1. Same size, different bytes (swap happened): running older version preserves backup.
        fs::write(&target, &new_same_len).unwrap();
        fs::write(&backup, &old_same_len).unwrap();
        let pending = PendingInstall {
            from_version: Version::new(0, 4, 1),
            to_version: Version::new(0, 4, 2),
            target_path: target.clone(),
            staged_path: staged.clone(),
            backup_path: backup.clone(),
        };
        let mut state = UpdateState {
            pending_install: Some(pending.clone()),
            ..Default::default()
        };
        state.save_to(&state_path).unwrap();

        let outcome = confirm_or_recover_launch(
            Version::new(0, 4, 1),
            Some(&backup),
            &mut state,
            Some(&state_path),
        )
        .unwrap();
        assert_eq!(outcome, RecoveryOutcome::None);
        assert!(backup.exists());
        assert_eq!(state.pending_install, Some(pending.clone()));

        // 2. Copy-fallback backup (distinct inodes, identical bytes): truly interrupted before
        //    swap -> removes backup and staged file, clears pending, reports Interrupted.
        fs::write(&target, &old_same_len).unwrap();
        fs::write(&backup, &old_same_len).unwrap();
        fs::write(&staged, &new_same_len).unwrap();
        let outcome = confirm_or_recover_launch(
            Version::new(0, 4, 1),
            Some(&target),
            &mut state,
            Some(&state_path),
        )
        .unwrap();
        assert_eq!(
            outcome,
            RecoveryOutcome::Interrupted {
                from: Version::new(0, 4, 1),
                to: Version::new(0, 4, 2),
            }
        );
        assert!(!backup.exists());
        assert!(!staged.exists());
        assert!(state.pending_install.is_none());
        assert_eq!(fs::read(&target).unwrap(), old_same_len);
    }
}
