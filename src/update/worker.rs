//! Update worker lane, state machine, and daily check schedule.

use crate::browser::{flatpak, hosts};
use crate::update::fetch::{
    Endpoint, FetchError, FetchedManifest, download_verified_artifact, fetch_verified_manifest,
};
use crate::update::helpers::{
    cleanup_installed_debs, refresh_helpers_if_needed, updates_download_dir,
};
use crate::update::install::{
    LaunchedAppImage, RecoveryOutcome, SwapPlan, check_install_dir, confirm_or_recover_launch,
    execute_appimage_swap,
};
use crate::update::manifest::{
    Artifact, BrowserKind, Decision, Target, VerifiedManifest, evaluate_manifest,
};
use crate::update::package::{Package, current_uid};
use crate::update::state::UpdateState;
use crate::update::trust::{Trust, UnavailableReason};
use crate::update::version::Version;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// 24 hours between successful daily checks.
pub const DAILY_INTERVAL_SECS: u64 = 24 * 60 * 60;
/// 1 hour before retrying a failed daily check.
pub const RETRY_INTERVAL_SECS: u64 = 60 * 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadPurpose {
    AppImage,
    Deb,
    Dmg,
    Extension(BrowserKind),
}

#[derive(Debug)]
pub enum UpdateRequest {
    Check {
        endpoint: Endpoint,
        trust: Trust,
        now_unix: u64,
        cancel: Arc<AtomicBool>,
    },
    Download {
        purpose: DownloadPurpose,
        endpoint: Endpoint,
        tag: String,
        artifact: Artifact,
        staging_dir: PathBuf,
        staging_prefix: String,
        cancel: Arc<AtomicBool>,
    },
}

#[derive(Debug)]
pub enum UpdateResponse {
    CheckDone {
        result: Result<FetchedManifest, FetchError>,
        checked_at_unix: u64,
    },
    DownloadProgress {
        purpose: DownloadPurpose,
        downloaded: u64,
        total: u64,
    },
    DownloadDone {
        purpose: DownloadPurpose,
        result: Result<PathBuf, FetchError>,
    },
}

/// Runs one update request on the dedicated update worker thread, streaming progress messages
/// through `emit` before the final response.
pub fn handle_update(req: UpdateRequest, mut emit: impl FnMut(UpdateResponse)) {
    match req {
        UpdateRequest::Check {
            endpoint,
            trust,
            now_unix,
            cancel,
        } => {
            let result = fetch_verified_manifest(&endpoint, &trust, now_unix, &cancel);
            emit(UpdateResponse::CheckDone {
                result,
                checked_at_unix: now_unix,
            });
        }
        UpdateRequest::Download {
            purpose,
            endpoint,
            tag,
            artifact,
            staging_dir,
            staging_prefix,
            cancel,
        } => {
            let mut last_reported: u64 = 0;
            let result = download_verified_artifact(
                &endpoint,
                &tag,
                &artifact,
                &staging_dir,
                &staging_prefix,
                &cancel,
                |downloaded, total| {
                    // Throttle progress notifications (~64 KiB or completion) to keep UI smooth.
                    if downloaded == total || downloaded.saturating_sub(last_reported) >= 64 * 1024
                    {
                        last_reported = downloaded;
                        emit(UpdateResponse::DownloadProgress {
                            purpose,
                            downloaded,
                            total,
                        });
                    }
                },
            );
            emit(UpdateResponse::DownloadDone { purpose, result });
        }
    }
}

/// Synchronous version for callers without a worker thread (tests).
pub fn handle_update_sync(req: UpdateRequest) -> UpdateResponse {
    let mut final_resp = None;
    handle_update(req, |resp| {
        if !matches!(resp, UpdateResponse::DownloadProgress { .. }) {
            final_resp = Some(resp);
        }
    });
    final_resp.expect("handle_update always emits a terminal response")
}

/// Extension artifact available alongside a release manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtensionOffer {
    pub browser: BrowserKind,
    pub installed: Option<Version>,
    pub artifact: Artifact,
    pub saved_path: Option<PathBuf>,
}

/// A verified release that is newer than the installed app (or has extension updates).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AvailableUpdate {
    pub tag: String,
    pub manifest: VerifiedManifest,
    pub artifact: Option<Artifact>,
    pub extensions: Vec<ExtensionOffer>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallPhase {
    WaitingForIdle,
    LockingVault,
    Swapping,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateStatus {
    Unavailable(UnavailableReason),
    Idle,
    Checking,
    UpToDate {
        checked_at_unix: u64,
    },
    Available(AvailableUpdate),
    Downloading {
        update: AvailableUpdate,
        purpose: DownloadPurpose,
        downloaded: u64,
        total: u64,
    },
    Ready {
        update: AvailableUpdate,
        staged_path: PathBuf,
    },
    Installing {
        update: AvailableUpdate,
        staged_path: PathBuf,
        phase: InstallPhase,
    },
    Failed {
        reason: String,
        available: Option<AvailableUpdate>,
    },
}

impl UpdateStatus {
    pub fn is_busy(&self) -> bool {
        matches!(
            self,
            Self::Checking | Self::Downloading { .. } | Self::Installing { .. }
        )
    }

    pub fn is_installing(&self) -> bool {
        matches!(self, Self::Installing { .. })
    }

    pub fn available(&self) -> Option<&AvailableUpdate> {
        match self {
            Self::Available(u)
            | Self::Downloading { update: u, .. }
            | Self::Ready { update: u, .. }
            | Self::Installing { update: u, .. } => Some(u),
            Self::Failed { available, .. } => available.as_ref(),
            _ => None,
        }
    }
}

/// Update controller state owned by [`crate::app_state::AppState`].
pub struct AppUpdate {
    pub status: UpdateStatus,
    pub package: Package,
    pub installed: Version,
    pub target: Target,
    pub trust: Result<Trust, UnavailableReason>,
    pub endpoint: Result<Endpoint, FetchError>,
    pub persisted: UpdateState,
    pub state_error: Option<String>,
    pub cancel: Arc<AtomicBool>,
    /// Verified AppImage identity recorded at launch (if running from our own AppImage).
    pub launched_appimage: Option<LaunchedAppImage>,
    /// Explanation when running an AppImage build that cannot self-replace.
    pub appimage_reason: Option<String>,
    /// Whether the user asked to install immediately once the download finishes.
    pub install_after_download: bool,
    /// Post-launch confirmation/recovery has run after the socket started listening.
    pub launch_confirmed: bool,
}

impl AppUpdate {
    pub fn load(config_dir: Option<&Path>) -> Self {
        let package = Package::current();
        let installed = Version::current();
        let target = Target::current_app();
        let trust = Trust::active();
        let endpoint = Endpoint::active();

        let (persisted, state_error) = match config_dir {
            Some(dir) => match UpdateState::load_from(&UpdateState::path_in(dir)) {
                Ok(s) => (s, None),
                Err(e) => (UpdateState::default(), Some(e)),
            },
            None => (UpdateState::default(), None),
        };

        let status = match (&trust, &state_error) {
            (Err(reason), _) => UpdateStatus::Unavailable(*reason),
            (Ok(_), Some(err)) => UpdateStatus::Failed {
                reason: err.clone(),
                available: None,
            },
            (Ok(_), None) => UpdateStatus::Idle,
        };

        let (launched_appimage, appimage_reason) = if package == Package::AppImage {
            match LaunchedAppImage::capture() {
                Ok(img) => (Some(img), None),
                Err(why) => (None, Some(why)),
            }
        } else {
            (None, None)
        };

        Self {
            status,
            package,
            installed,
            target,
            trust,
            endpoint,
            persisted,
            state_error,
            cancel: Arc::new(AtomicBool::new(false)),
            launched_appimage,
            appimage_reason,
            install_after_download: false,
            launch_confirmed: false,
        }
    }

    pub fn for_demo() -> Self {
        Self::load(None)
    }

    pub fn has_key(&self) -> bool {
        self.trust.is_ok()
    }

    /// Whether a daily background check should fire at `now_unix`.
    pub fn should_daily_check(&self, opted_in: bool, now_unix: u64) -> bool {
        should_run_daily_check(
            opted_in,
            self.package,
            self.has_key(),
            self.status.is_busy() || matches!(self.status, UpdateStatus::Ready { .. }),
            self.state_error.is_none(),
            self.persisted.last_check_ok_unix,
            self.persisted.last_check_err_unix,
            now_unix,
        )
    }

    /// Whether the status bar should display the compact "Update available" pill.
    pub fn show_status_bar_badge(&self) -> bool {
        let Some(avail) = self.status.available() else {
            return false;
        };
        if matches!(self.status, UpdateStatus::Failed { .. }) {
            return false;
        }
        self.persisted.later_version != Some(avail.manifest.version)
    }

    /// True once the install has entered Step 3 (locking vault / swapping), where browser
    /// requests must receive `busy` and cancellation is no longer possible.
    pub fn is_locked_for_install(&self) -> bool {
        matches!(
            self.status,
            UpdateStatus::Installing {
                phase: InstallPhase::LockingVault | InstallPhase::Swapping,
                ..
            }
        )
    }

    /// Validates that an AppImage self-update can stage into the running image's directory.
    pub fn appimage_staging_dir(&self) -> Result<(PathBuf, String), String> {
        let img = self.launched_appimage.as_ref().ok_or_else(|| {
            self.appimage_reason.clone().unwrap_or_else(|| {
                "This build is not running from a replaceable AppImage. Download the new version \
                 from the releases page."
                    .to_owned()
            })
        })?;
        let dir = img.parent_dir()?.to_path_buf();
        let uid = current_uid().ok();
        check_install_dir(&dir, uid)?;
        let prefix = img.file_name_str()?;
        Ok((dir, prefix))
    }

    /// Prepares a download request for the currently available app artifact.
    pub fn begin_app_download(
        &mut self,
        purpose: DownloadPurpose,
        staging_dir: PathBuf,
        staging_prefix: String,
    ) -> Result<UpdateRequest, String> {
        let avail = self
            .status
            .available()
            .cloned()
            .ok_or_else(|| "No update is currently available.".to_owned())?;
        let artifact = avail.artifact.clone().ok_or_else(|| {
            "This release has no downloadable package for your platform.".to_owned()
        })?;
        let endpoint = self.endpoint.as_ref().cloned().map_err(|e| e.to_string())?;
        let total = artifact.size;

        self.cancel = Arc::new(AtomicBool::new(false));
        self.status = UpdateStatus::Downloading {
            update: avail.clone(),
            purpose,
            downloaded: 0,
            total,
        };
        Ok(UpdateRequest::Download {
            purpose,
            endpoint,
            tag: avail.tag,
            artifact,
            staging_dir,
            staging_prefix,
            cancel: self.cancel.clone(),
        })
    }

    /// Prepares a check request if allowed (has key, no corrupt state, not already busy).
    pub fn begin_check(&mut self, now_unix: u64) -> Option<UpdateRequest> {
        let trust = match &self.trust {
            Ok(t) => t.clone(),
            Err(reason) => {
                self.status = UpdateStatus::Unavailable(*reason);
                return None;
            }
        };
        if let Some(err) = &self.state_error {
            self.status = UpdateStatus::Failed {
                reason: err.clone(),
                available: None,
            };
            return None;
        }
        if self.status.is_busy() {
            return None;
        }
        let endpoint = match &self.endpoint {
            Ok(ep) => ep.clone(),
            Err(e) => {
                self.status = UpdateStatus::Failed {
                    reason: e.to_string(),
                    available: None,
                };
                return None;
            }
        };

        self.cancel = Arc::new(AtomicBool::new(false));
        self.status = UpdateStatus::Checking;
        Some(UpdateRequest::Check {
            endpoint,
            trust,
            now_unix,
            cancel: self.cancel.clone(),
        })
    }

    /// Applies a `CheckDone` response, enforcing monotonic anti-replay floor persistence BEFORE
    /// offering an update.
    pub fn apply_check_done(
        &mut self,
        result: Result<FetchedManifest, FetchError>,
        checked_at_unix: u64,
        config_dir: Option<&Path>,
    ) {
        let save_err = |persisted: &mut UpdateState| {
            persisted.last_check_err_unix = Some(checked_at_unix);
            if let Some(dir) = config_dir {
                let _ = persisted.save_to(&UpdateState::path_in(dir));
            }
        };

        let fetched = match result {
            Ok(f) => f,
            Err(FetchError::Cancelled) => {
                self.status = UpdateStatus::Idle;
                return;
            }
            Err(err) => {
                save_err(&mut self.persisted);
                self.status = UpdateStatus::Failed {
                    reason: err.to_string(),
                    available: None,
                };
                return;
            }
        };

        let floor = self.persisted.floor(&self.target);
        match evaluate_manifest(fetched.manifest, &self.target, Some(self.installed), floor) {
            Err(err) => {
                save_err(&mut self.persisted);
                self.status = UpdateStatus::Failed {
                    reason: err.to_string(),
                    available: None,
                };
            }
            Ok(Decision::NoTarget { .. }) => {
                self.persisted.last_check_ok_unix = Some(checked_at_unix);
                if let Some(dir) = config_dir {
                    let _ = self.persisted.save_to(&UpdateState::path_in(dir));
                }
                self.status = UpdateStatus::UpToDate { checked_at_unix };
            }
            Ok(Decision::UpToDate { manifest }) => {
                if let Some(dir) = config_dir {
                    if let Err(e) = self.persisted.persist_verified_floor(
                        &UpdateState::path_in(dir),
                        &self.target,
                        manifest.version,
                        checked_at_unix,
                    ) {
                        self.status = UpdateStatus::Failed {
                            reason: e,
                            available: None,
                        };
                        return;
                    }
                } else {
                    self.persisted.raise_floor(&self.target, manifest.version);
                    self.persisted.last_check_ok_unix = Some(checked_at_unix);
                }
                self.status = UpdateStatus::UpToDate { checked_at_unix };
            }
            Ok(Decision::Available { manifest, artifact }) => {
                // Store the new floor on disk BEFORE offering; if that fails, don't offer.
                if let Some(dir) = config_dir {
                    if let Err(e) = self.persisted.persist_verified_floor(
                        &UpdateState::path_in(dir),
                        &self.target,
                        manifest.version,
                        checked_at_unix,
                    ) {
                        self.status = UpdateStatus::Failed {
                            reason: e,
                            available: None,
                        };
                        return;
                    }
                } else {
                    self.persisted.raise_floor(&self.target, manifest.version);
                    self.persisted.last_check_ok_unix = Some(checked_at_unix);
                }

                let extensions = self.matching_extension_offers(&manifest);
                self.status = UpdateStatus::Available(AvailableUpdate {
                    tag: fetched.tag,
                    manifest,
                    artifact,
                    extensions,
                });
            }
        }
    }

    fn matching_extension_offers(&self, manifest: &VerifiedManifest) -> Vec<ExtensionOffer> {
        let mut out = Vec::new();
        for browser in [BrowserKind::Chromium, BrowserKind::Firefox] {
            let ext_target = Target::Extension { browser };
            let Some(art) = manifest.artifact_for(&ext_target) else {
                continue;
            };
            let installed = self
                .persisted
                .extensions_seen
                .get(browser.as_str())
                .copied()
                .flatten();
            let floor = self.persisted.floor(&ext_target);
            if matches!(
                evaluate_manifest(manifest.clone(), &ext_target, installed, floor),
                Ok(Decision::Available { .. })
            ) {
                out.push(ExtensionOffer {
                    browser,
                    installed,
                    artifact: art.clone(),
                    saved_path: None,
                });
            }
        }
        out
    }

    pub fn cancel_active(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// Dismisses the status-bar update badge for the currently available version.
    pub fn defer_later(&mut self, config_dir: Option<&Path>) {
        if let Some(avail) = self.status.available() {
            self.persisted.later_version = Some(avail.manifest.version);
            if let Some(dir) = config_dir {
                let _ = self.persisted.save_to(&UpdateState::path_in(dir));
            }
        }
    }
}

/// Pure scheduling predicate for daily background update checks.
#[allow(clippy::too_many_arguments)]
pub fn should_run_daily_check(
    opted_in: bool,
    package: Package,
    has_key: bool,
    busy: bool,
    state_ok: bool,
    last_ok_unix: Option<u64>,
    last_err_unix: Option<u64>,
    now_unix: u64,
) -> bool {
    if !opted_in || package.is_source() || !has_key || busy || !state_ok {
        return false;
    }
    match (last_ok_unix, last_err_unix) {
        (Some(ok_t), Some(err_t)) if err_t >= ok_t => {
            now_unix.saturating_sub(err_t) >= RETRY_INTERVAL_SECS
        }
        (None, Some(err_t)) => now_unix.saturating_sub(err_t) >= RETRY_INTERVAL_SECS,
        (Some(ok_t), _) => now_unix.saturating_sub(ok_t) >= DAILY_INTERVAL_SECS,
        (None, None) => true,
    }
}

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl crate::app_state::AppState {
    /// Number of pass and Orkestia requests currently in flight on the worker.
    pub fn in_flight_requests(&self) -> usize {
        self.worker.as_ref().map_or(0, |w| w.in_flight())
    }

    /// Manually triggers an update check (Settings → Updates → Check now).
    pub fn check_for_updates(&mut self) {
        self.check_for_updates_at(now_unix());
    }

    pub fn check_for_updates_at(&mut self, now: u64) {
        if let Some(req) = self.update.begin_check(now) {
            self.request(crate::worker::WorkerRequest::Update(req));
        }
    }

    /// Starts a daily background update check if opted in, packaged, keyed, and due at `now`.
    pub fn maybe_start_daily_update_check(&mut self, now: u64) -> bool {
        if !self
            .update
            .should_daily_check(self.config.update_checks_daily, now)
        {
            return false;
        }
        if let Some(req) = self.update.begin_check(now) {
            self.request(crate::worker::WorkerRequest::Update(req));
            return true;
        }
        false
    }

    /// Handles a response from the update worker lane.
    pub fn apply_update(&mut self, resp: UpdateResponse, tx: Option<&mut rune::Tx>) {
        match resp {
            UpdateResponse::CheckDone {
                result,
                checked_at_unix,
            } => {
                self.update
                    .apply_check_done(result, checked_at_unix, self.config_dir.as_deref());
            }
            UpdateResponse::DownloadProgress {
                purpose,
                downloaded,
                total,
            } => {
                if let UpdateStatus::Downloading {
                    purpose: cur,
                    downloaded: d,
                    total: t,
                    ..
                } = &mut self.update.status
                    && *cur == purpose
                {
                    *d = downloaded;
                    *t = total;
                }
            }
            UpdateResponse::DownloadDone { purpose, result } => {
                let prev = match &self.update.status {
                    UpdateStatus::Downloading { update, .. } => Some(update.clone()),
                    _ => self.update.status.available().cloned(),
                };
                let auto_install = std::mem::take(&mut self.update.install_after_download);
                match result {
                    Ok(staged_path) => {
                        if let Some(mut update) = prev {
                            match purpose {
                                DownloadPurpose::AppImage | DownloadPurpose::Dmg => {
                                    self.update.status = UpdateStatus::Ready {
                                        update,
                                        staged_path,
                                    };
                                    if auto_install && purpose == DownloadPurpose::AppImage {
                                        self.begin_install_ready_update(tx);
                                    }
                                }
                                DownloadPurpose::Deb => {
                                    let final_path = match update.artifact.as_ref() {
                                        Some(art) => {
                                            let dest = staged_path.with_file_name(&art.file);
                                            if let Err(e) = std::fs::rename(&staged_path, &dest) {
                                                let _ = std::fs::remove_file(&staged_path);
                                                self.update.status = UpdateStatus::Failed {
                                                    reason: format!(
                                                        "saving {}: {e}",
                                                        dest.display()
                                                    ),
                                                    available: Some(update),
                                                };
                                                return;
                                            }
                                            dest
                                        }
                                        None => staged_path,
                                    };
                                    self.update.status = UpdateStatus::Ready {
                                        update,
                                        staged_path: final_path,
                                    };
                                }
                                DownloadPurpose::Extension(browser) => {
                                    if let Some(ext) =
                                        update.extensions.iter_mut().find(|e| e.browser == browser)
                                    {
                                        let dest = staged_path.with_file_name(&ext.artifact.file);
                                        if let Err(e) = std::fs::rename(&staged_path, &dest) {
                                            let _ = std::fs::remove_file(&staged_path);
                                            self.update.status = UpdateStatus::Failed {
                                                reason: format!("saving {}: {e}", dest.display()),
                                                available: Some(update),
                                            };
                                            return;
                                        }
                                        ext.saved_path = Some(dest.clone());
                                        let target = Target::Extension { browser };
                                        self.update
                                            .persisted
                                            .raise_floor(&target, update.manifest.version);
                                        if let Some(dir) = self.config_dir.as_deref() {
                                            let _ = self
                                                .update
                                                .persisted
                                                .save_to(&UpdateState::path_in(dir));
                                        }
                                        self.set_toast(
                                            format!(
                                                "Saved verified {} extension to {}",
                                                browser.as_str(),
                                                dest.display()
                                            ),
                                            false,
                                        );
                                    }
                                    self.update.status = UpdateStatus::Available(update);
                                }
                            }
                        }
                    }
                    Err(FetchError::Cancelled) => {
                        self.update.status = match prev {
                            Some(update) => UpdateStatus::Available(update),
                            None => UpdateStatus::Idle,
                        };
                    }
                    Err(err) => {
                        self.update.status = UpdateStatus::Failed {
                            reason: err.to_string(),
                            available: prev,
                        };
                    }
                }
            }
        }
    }

    /// Records an extension's `hello` handshake version and browser in `updates.json`.
    pub fn record_extension_hello(&mut self, version: Option<&str>, browser: Option<&str>) {
        let parsed = version.and_then(|v| v.parse::<Version>().ok());
        let key = match browser {
            Some("chromium") => "chromium",
            Some("firefox") => "firefox",
            _ => "unknown",
        };
        if self.update.persisted.record_extension(key, parsed)
            && let Some(dir) = self.config_dir.as_deref()
        {
            let _ = self.update.persisted.save_to(&UpdateState::path_in(dir));
        }
    }

    /// Downloads the verified `.deb` package into `$XDG_DATA_HOME/passgui/updates/` (mode 0700).
    /// Never runs `apt` or elevates.
    pub fn download_deb_update(&mut self) {
        self.update.install_after_download = false;
        let home = match hosts::home_dir() {
            Some(h) => h,
            None => {
                let avail = self.update.status.available().cloned();
                self.update.status = UpdateStatus::Failed {
                    reason: "$HOME isn't set".into(),
                    available: avail,
                };
                return;
            }
        };
        let dir = match updates_download_dir(&home) {
            Ok(d) => d,
            Err(why) => {
                let avail = self.update.status.available().cloned();
                self.update.status = UpdateStatus::Failed {
                    reason: why,
                    available: avail,
                };
                return;
            }
        };
        match self
            .update
            .begin_app_download(DownloadPurpose::Deb, dir, "passgui.deb".into())
        {
            Ok(req) => self.request(crate::worker::WorkerRequest::Update(req)),
            Err(why) => {
                let avail = self.update.status.available().cloned();
                self.update.status = UpdateStatus::Failed {
                    reason: why,
                    available: avail,
                };
            }
        }
    }

    /// Downloads the verified browser extension ZIP into `$XDG_DATA_HOME/passgui/updates/`
    /// without extracting it.
    pub fn download_extension_update(&mut self, browser: BrowserKind) {
        let Some(avail) = self.update.status.available().cloned() else {
            return;
        };
        let Some(ext) = avail
            .extensions
            .iter()
            .find(|e| e.browser == browser)
            .cloned()
        else {
            return;
        };
        let home = match hosts::home_dir() {
            Some(h) => h,
            None => {
                self.update.status = UpdateStatus::Failed {
                    reason: "$HOME isn't set".into(),
                    available: Some(avail),
                };
                return;
            }
        };
        let dir = match updates_download_dir(&home) {
            Ok(d) => d,
            Err(why) => {
                self.update.status = UpdateStatus::Failed {
                    reason: why,
                    available: Some(avail),
                };
                return;
            }
        };
        let endpoint = match self.update.endpoint.as_ref() {
            Ok(ep) => ep.clone(),
            Err(e) => {
                self.update.status = UpdateStatus::Failed {
                    reason: e.to_string(),
                    available: Some(avail),
                };
                return;
            }
        };
        let purpose = DownloadPurpose::Extension(browser);
        let total = ext.artifact.size;
        self.update.cancel = Arc::new(AtomicBool::new(false));
        self.update.status = UpdateStatus::Downloading {
            update: avail.clone(),
            purpose,
            downloaded: 0,
            total,
        };
        self.request(crate::worker::WorkerRequest::Update(
            UpdateRequest::Download {
                purpose,
                endpoint,
                tag: avail.tag,
                artifact: ext.artifact,
                staging_dir: dir,
                staging_prefix: format!("extension-{}", browser.as_str()),
                cancel: self.update.cancel.clone(),
            },
        ));
    }

    /// Starts downloading the available AppImage update (without installing yet).
    pub fn download_appimage_update(&mut self) {
        self.update.install_after_download = false;
        let (dir, prefix) = match self.update.appimage_staging_dir() {
            Ok(v) => v,
            Err(why) => {
                let avail = self.update.status.available().cloned();
                self.update.status = UpdateStatus::Failed {
                    reason: why,
                    available: avail,
                };
                return;
            }
        };
        match self
            .update
            .begin_app_download(DownloadPurpose::AppImage, dir, prefix)
        {
            Ok(req) => self.request(crate::worker::WorkerRequest::Update(req)),
            Err(why) => {
                let avail = self.update.status.available().cloned();
                self.update.status = UpdateStatus::Failed {
                    reason: why,
                    available: avail,
                };
            }
        }
    }

    /// Primary "Install and quit" action for AppImage updates.
    ///
    /// - If `Available`: downloads into a hidden sibling file first, then proceeds to install.
    /// - If `Ready`: immediately enters Step 2 (`WaitingForIdle`).
    pub fn install_appimage_update(&mut self, tx: Option<&mut rune::Tx>) {
        match &self.update.status {
            UpdateStatus::Ready { .. } => self.begin_install_ready_update(tx),
            UpdateStatus::Available(_)
            | UpdateStatus::Failed {
                available: Some(_), ..
            } => {
                self.update.install_after_download = true;
                let (dir, prefix) = match self.update.appimage_staging_dir() {
                    Ok(v) => v,
                    Err(why) => {
                        self.update.install_after_download = false;
                        let avail = self.update.status.available().cloned();
                        self.update.status = UpdateStatus::Failed {
                            reason: why,
                            available: avail,
                        };
                        return;
                    }
                };
                match self
                    .update
                    .begin_app_download(DownloadPurpose::AppImage, dir, prefix)
                {
                    Ok(req) => self.request(crate::worker::WorkerRequest::Update(req)),
                    Err(why) => {
                        self.update.install_after_download = false;
                        let avail = self.update.status.available().cloned();
                        self.update.status = UpdateStatus::Failed {
                            reason: why,
                            available: avail,
                        };
                    }
                }
            }
            _ => {}
        }
    }

    /// Enters Step 2 (`WaitingForIdle`) for an already-staged `Ready` update.
    pub fn begin_install_ready_update(&mut self, tx: Option<&mut rune::Tx>) {
        let (update, staged_path) = match &self.update.status {
            UpdateStatus::Ready {
                update,
                staged_path,
            } => (update.clone(), staged_path.clone()),
            _ => return,
        };
        self.update.status = UpdateStatus::Installing {
            update,
            staged_path,
            phase: InstallPhase::WaitingForIdle,
        };
        self.advance_pending_install(tx);
    }

    /// Whether passGUI is idle enough to begin locking and swapping the AppImage (Step 2).
    pub fn is_idle_for_update_install(&self) -> bool {
        self.in_flight_requests() == 0
            && self.passkey_prompt.is_none()
            && self.passkey_job.is_none()
    }

    /// Advances Step 2 (`WaitingForIdle`) -> Step 3 (`LockingVault`) once idle.
    pub fn advance_pending_install(&mut self, tx: Option<&mut rune::Tx>) {
        let ready_to_lock = matches!(
            self.update.status,
            UpdateStatus::Installing {
                phase: InstallPhase::WaitingForIdle,
                ..
            }
        ) && self.is_idle_for_update_install();
        if !ready_to_lock {
            return;
        }
        if let UpdateStatus::Installing { phase, .. } = &mut self.update.status {
            *phase = InstallPhase::LockingVault;
        }
        // Step 3: lock vault, clear secret clipboard, and wait for `GpgLocked`.
        self.lock_vault(tx);
    }

    /// Called from `apply_response(WorkerResponse::GpgLocked)` to run Steps 4–8 after the vault
    /// is locked and clipboard cleared.
    pub(crate) fn on_gpg_locked_for_update(&mut self, tx: Option<&mut rune::Tx>) -> bool {
        let (update, staged_path) = match &self.update.status {
            UpdateStatus::Installing {
                update,
                staged_path,
                phase: InstallPhase::LockingVault,
            } => (update.clone(), staged_path.clone()),
            _ => return false,
        };
        if let UpdateStatus::Installing { phase, .. } = &mut self.update.status {
            *phase = InstallPhase::Swapping;
        }

        let Some(launched) = self.update.launched_appimage.clone() else {
            let _ = std::fs::remove_file(&staged_path);
            self.update.status = UpdateStatus::Failed {
                reason: "Not running from a replaceable AppImage.".into(),
                available: Some(update),
            };
            return true;
        };
        let Some(artifact) = update.artifact.clone() else {
            let _ = std::fs::remove_file(&staged_path);
            self.update.status = UpdateStatus::Failed {
                reason: "No AppImage artifact in manifest.".into(),
                available: Some(update),
            };
            return true;
        };

        let state_path = self.config_dir.as_deref().map(UpdateState::path_in);
        let uid = current_uid().ok();
        let res = execute_appimage_swap(SwapPlan {
            launched: &launched,
            staged_path: &staged_path,
            expected_size: artifact.size,
            expected_sha256: artifact.sha256,
            from_version: self.update.installed,
            to_version: update.manifest.version,
            state_path: state_path.as_deref(),
            state: &mut self.update.persisted,
            expected_uid: uid,
        });

        match res {
            Ok(_pending) => {
                // Step 8: quit cleanly.
                if let Some(tx) = tx {
                    tx.quit();
                }
            }
            Err(reason) => {
                self.update.status = UpdateStatus::Failed {
                    reason,
                    available: Some(update),
                };
            }
        }
        true
    }

    /// Cancels an active download or pre-lock install (closing the window or update dialog before
    /// Step 3 cancels; closing to tray or ordinary quit never installs).
    pub fn cancel_update_before_lock(&mut self) {
        self.update.install_after_download = false;
        match &self.update.status {
            UpdateStatus::Downloading { update, .. } => {
                self.update.cancel_active();
                self.update.status = UpdateStatus::Available(update.clone());
            }
            UpdateStatus::Installing {
                update,
                staged_path,
                phase: InstallPhase::WaitingForIdle,
            } => {
                let _ = std::fs::remove_file(staged_path);
                self.update.status = UpdateStatus::Available(update.clone());
            }
            _ => {}
        }
    }

    /// Runs once after the IPC socket is listening and the first tick executes: confirms a
    /// completed swap (removing `.previous`) or recovers from an interrupted install.
    pub fn confirm_update_launch(&mut self) {
        if self.update.launch_confirmed {
            return;
        }
        self.update.launch_confirmed = true;
        let running_path = self
            .update
            .launched_appimage
            .as_ref()
            .map(|l| l.path.as_path());
        let state_path = self.config_dir.as_deref().map(UpdateState::path_in);
        match confirm_or_recover_launch(
            self.update.installed,
            running_path,
            &mut self.update.persisted,
            state_path.as_deref(),
        ) {
            Ok(RecoveryOutcome::Confirmed { version }) => {
                self.set_toast(format!("Updated passGUI to {version}"), false);
            }
            Ok(RecoveryOutcome::Interrupted { to, .. }) => {
                self.update.status = UpdateStatus::Failed {
                    reason: format!(
                        "The previous update to {to} was interrupted and cleaned up. You can \
                         retry from Settings."
                    ),
                    available: None,
                };
                self.set_toast(format!("Previous update to {to} was interrupted"), true);
            }
            Ok(RecoveryOutcome::None) => {}
            Err(e) => {
                self.update.status = UpdateStatus::Failed {
                    reason: e,
                    available: None,
                };
            }
        }

        // Refresh installed native helpers (host, launcher, Flatpak relay) and clean up old .debs.
        if let Some(home) = hosts::home_dir() {
            let updates_dir = flatpak::data_home(&home).join("passgui/updates");
            if updates_dir.is_dir() {
                cleanup_installed_debs(&updates_dir, self.update.installed);
            }
            let host_src = std::env::current_exe()
                .ok()
                .map(|e| e.with_file_name(hosts::HOST_BINARY))
                .filter(|p| p.is_file());
            let relay_src = flatpak::find_relay_source();
            let running_path = self
                .update
                .launched_appimage
                .as_ref()
                .map(|l| l.path.as_path());
            if let Err(e) = refresh_helpers_if_needed(
                self.update.package,
                self.update.installed,
                running_path,
                &home,
                host_src.as_deref(),
                relay_src.as_deref(),
                &mut self.update.persisted,
                state_path.as_deref(),
            ) {
                self.set_toast(format!("Could not refresh browser helpers: {e}"), true);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daily_schedule_respects_opt_in_package_key_busy_and_intervals() {
        let t0 = 1_800_000_000u64;

        // Opt-in off -> never
        assert!(!should_run_daily_check(
            false,
            Package::AppImage,
            true,
            false,
            true,
            None,
            None,
            t0
        ));

        // Source package -> never
        assert!(!should_run_daily_check(
            true,
            Package::Source,
            true,
            false,
            true,
            None,
            None,
            t0
        ));

        // No key -> never
        assert!(!should_run_daily_check(
            true,
            Package::AppImage,
            false,
            false,
            true,
            None,
            None,
            t0
        ));

        // Already running / busy -> never
        assert!(!should_run_daily_check(
            true,
            Package::AppImage,
            true,
            true,
            true,
            None,
            None,
            t0
        ));

        // Corrupt state -> never
        assert!(!should_run_daily_check(
            true,
            Package::AppImage,
            true,
            false,
            false,
            None,
            None,
            t0
        ));

        // Never checked before -> runs immediately
        assert!(should_run_daily_check(
            true,
            Package::AppImage,
            true,
            false,
            true,
            None,
            None,
            t0
        ));

        // 24h after good check
        assert!(!should_run_daily_check(
            true,
            Package::AppImage,
            true,
            false,
            true,
            Some(t0),
            None,
            t0 + DAILY_INTERVAL_SECS - 1
        ));
        assert!(should_run_daily_check(
            true,
            Package::AppImage,
            true,
            false,
            true,
            Some(t0),
            None,
            t0 + DAILY_INTERVAL_SECS
        ));

        // 1h after failed check
        assert!(!should_run_daily_check(
            true,
            Package::Deb,
            true,
            false,
            true,
            Some(t0 - 10_000),
            Some(t0),
            t0 + RETRY_INTERVAL_SECS - 1
        ));
        assert!(should_run_daily_check(
            true,
            Package::Deb,
            true,
            false,
            true,
            Some(t0 - 10_000),
            Some(t0),
            t0 + RETRY_INTERVAL_SECS
        ));
    }

    #[test]
    fn no_second_check_starts_while_one_runs_and_no_key_refuses_check() {
        let mut up = AppUpdate::load(None);

        // Simulate a build with no verification key: begin_check must refuse and mark Unavailable.
        up.trust = Err(UnavailableReason::NoKey);
        up.status = UpdateStatus::Idle;
        assert!(up.begin_check(1_800_000_000).is_none());
        assert_eq!(
            up.status,
            UpdateStatus::Unavailable(UnavailableReason::NoKey)
        );

        // Same when the verification key is invalid.
        up.trust = Err(UnavailableReason::InvalidKey);
        up.status = UpdateStatus::Idle;
        assert!(up.begin_check(1_800_000_000).is_none());
        assert_eq!(
            up.status,
            UpdateStatus::Unavailable(UnavailableReason::InvalidKey)
        );

        // Inject a key to verify no second check starts while Checking.
        let mut seed = [0u8; 32];
        getrandom::fill(&mut seed).unwrap();
        let sk = ed25519_dalek::SigningKey::from_bytes(&seed);
        up.trust = Ok(Trust::for_unit_test(sk.verifying_key().to_bytes()).unwrap());
        up.endpoint = Ok(Endpoint::github());
        up.status = UpdateStatus::Idle;

        assert!(up.begin_check(1_800_000_000).is_some());
        assert_eq!(up.status, UpdateStatus::Checking);
        assert!(
            up.begin_check(1_800_000_001).is_none(),
            "must not start a second check while one is running"
        );
    }

    #[test]
    fn install_waits_for_idle_locks_vault_and_clears_clipboard_before_swap() {
        use crate::app_state::AppState;
        use crate::browser::protocol::{Envelope, Outbox};
        use crate::browser::requests::PasskeyPrompt;
        use crate::update::manifest::{Artifact, ArtifactKind, VerifiedManifest};
        use crate::update::package::APPIMAGE_MAGIC;
        use crate::vault::PassBackend;
        use sha2::{Digest, Sha256};
        use std::sync::mpsc;

        let dir = tempfile::tempdir().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let make_img = |label: &[u8]| {
            let mut b = vec![0x7f, b'E', b'L', b'F', 2, 1, 1, 0];
            b.extend_from_slice(APPIMAGE_MAGIC);
            b.extend_from_slice(label);
            b
        };
        let old_bytes = make_img(b"0.4.1");
        let new_bytes = make_img(b"0.4.2-new");
        let img_path = dir.path().join("passGUI.AppImage");
        let staged_path = dir.path().join(".passGUI.AppImage.staging.1.0");
        std::fs::write(&img_path, &old_bytes).unwrap();
        std::fs::write(&staged_path, &new_bytes).unwrap();

        let digest: [u8; 32] = Sha256::digest(&new_bytes).into();
        let artifact = Artifact {
            kind: ArtifactKind::AppImage,
            os: Some("linux".into()),
            arch: Some("x86_64".into()),
            browser: None,
            file: "passGUI-0.4.2-x86_64.AppImage".into(),
            size: new_bytes.len() as u64,
            sha256: digest,
            sha256_hex: String::new(),
        };
        let available = AvailableUpdate {
            tag: "v0.4.2".into(),
            manifest: VerifiedManifest {
                schema: 1,
                product: "passgui".into(),
                version: Version::new(0, 4, 2),
                commit: "0123456789abcdef0123456789abcdef01234567".into(),
                expires: 1_900_000_000,
                artifacts: vec![artifact.clone()],
            },
            artifact: Some(artifact),
            extensions: Vec::new(),
        };

        let mut state = AppState::new(
            PassBackend::new(dir.path().join("store"), None),
            None,
            Some(dir.path().to_path_buf()),
        );
        state.update.package = Package::AppImage;
        state.update.installed = Version::new(0, 4, 1);
        state.update.launched_appimage =
            Some(LaunchedAppImage::from_path(img_path.clone()).unwrap());
        state.update.status = UpdateStatus::Ready {
            update: available.clone(),
            staged_path: staged_path.clone(),
        };
        state.active_entry = Some(crate::pass_format::ParsedEntry::parse("secret\n"));

        // 1. Passkey prompt delays install in WaitingForIdle.
        state.passkey_prompt = Some(PasskeyPrompt::demo_sign_in());
        state.begin_install_ready_update(None);
        assert!(matches!(
            state.update.status,
            UpdateStatus::Installing {
                phase: InstallPhase::WaitingForIdle,
                ..
            }
        ));
        assert_eq!(std::fs::read(&img_path).unwrap(), old_bytes);

        // 2. Passkey job (index rebuild) also delays install.
        state.passkey_prompt = None;
        state.passkey_job = Some("Rebuilding index…");
        state.advance_pending_install(None);
        assert!(matches!(
            state.update.status,
            UpdateStatus::Installing {
                phase: InstallPhase::WaitingForIdle,
                ..
            }
        ));
        assert_eq!(std::fs::read(&img_path).unwrap(), old_bytes);

        // 3. Closing window before Step 3 cancels the waiting install and leaves image intact.
        state.cancel_update_before_lock();
        assert!(matches!(state.update.status, UpdateStatus::Available(_)));
        assert_eq!(std::fs::read(&img_path).unwrap(), old_bytes);

        // 4. Browser IPC gets `busy` once LockingVault starts.
        std::fs::write(&staged_path, &new_bytes).unwrap();
        state.passkey_job = None;
        state.update.status = UpdateStatus::Installing {
            update: available.clone(),
            staged_path: staged_path.clone(),
            phase: InstallPhase::LockingVault,
        };
        let (tx, rx) = mpsc::channel();
        let env: Envelope =
            serde_json::from_str(r#"{"id":7,"type":"list_logins","url":"https://example.org"}"#)
                .unwrap();
        state.handle_browser_request(env, Outbox { conn: 1, tx });
        let reply = rx.recv().unwrap();
        assert_eq!(reply["ok"], false);
        assert_eq!(reply["error"], "busy");

        // 5. Once idle, advance_pending_install locks the vault and completes the swap (sync mode).
        state.update.status = UpdateStatus::Ready {
            update: available,
            staged_path: staged_path.clone(),
        };
        state.active_entry = Some(crate::pass_format::ParsedEntry::parse("secret\n"));
        state.begin_install_ready_update(None);
        assert!(
            state.active_entry.is_none(),
            "vault must be locked before swap"
        );
        assert!(state.clipboard_secret.is_none());
        assert_eq!(std::fs::read(&img_path).unwrap(), new_bytes);
        assert_eq!(
            std::fs::read(img_path.with_file_name("passGUI.AppImage.previous")).unwrap(),
            old_bytes
        );
    }

    #[test]
    fn ctrl_q_with_ready_update_does_not_install() {
        use crate::app_state::AppState;
        use crate::ui::view;
        use crate::update::manifest::{Artifact, ArtifactKind, VerifiedManifest};
        use crate::update::package::APPIMAGE_MAGIC;
        use rune::{Env, Key, Runtime};
        use sha2::{Digest, Sha256};

        let dir = tempfile::tempdir().unwrap();
        let mut old_bytes = vec![0x7f, b'E', b'L', b'F', 2, 1, 1, 0];
        old_bytes.extend_from_slice(APPIMAGE_MAGIC);
        old_bytes.extend_from_slice(b"0.4.1");
        let mut new_bytes = vec![0x7f, b'E', b'L', b'F', 2, 1, 1, 0];
        new_bytes.extend_from_slice(APPIMAGE_MAGIC);
        new_bytes.extend_from_slice(b"0.4.2");

        let img = dir.path().join("passGUI.AppImage");
        let staged = dir.path().join(".passGUI.AppImage.staging.1.0");
        std::fs::write(&img, &old_bytes).unwrap();
        std::fs::write(&staged, &new_bytes).unwrap();

        let digest: [u8; 32] = Sha256::digest(&new_bytes).into();
        let artifact = Artifact {
            kind: ArtifactKind::AppImage,
            os: Some("linux".into()),
            arch: Some("x86_64".into()),
            browser: None,
            file: "passGUI-0.4.2-x86_64.AppImage".into(),
            size: new_bytes.len() as u64,
            sha256: digest,
            sha256_hex: String::new(),
        };
        let available = AvailableUpdate {
            tag: "v0.4.2".into(),
            manifest: VerifiedManifest {
                schema: 1,
                product: "passgui".into(),
                version: Version::new(0, 4, 2),
                commit: "0123456789abcdef0123456789abcdef01234567".into(),
                expires: 1_900_000_000,
                artifacts: vec![artifact.clone()],
            },
            artifact: Some(artifact),
            extensions: Vec::new(),
        };

        let mut state = AppState::demo(true);
        state.update.package = Package::AppImage;
        state.update.launched_appimage = Some(LaunchedAppImage::from_path(img.clone()).unwrap());
        state.update.status = UpdateStatus::Ready {
            update: available,
            staged_path: staged,
        };

        let mut rt = Runtime::new(
            state,
            view,
            (1080.0, 680.0),
            Env {
                system_dark: true,
                scale: 1.0,
            },
        );
        rt.on_key = Some(crate::ui::on_key);
        rt.frame(0.0);
        rt.key(Key::Command('q').into());
        rt.frame(1.0 / 60.0);

        assert!(
            matches!(rt.state.update.status, UpdateStatus::Ready { .. }),
            "ordinary Ctrl+Q must never trigger installation"
        );
        assert_eq!(std::fs::read(&img).unwrap(), old_bytes);
    }
}
