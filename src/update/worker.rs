//! Update worker lane, state machine, and daily check schedule.

use crate::update::fetch::{
    Endpoint, FetchError, FetchedManifest, download_verified_artifact, fetch_verified_manifest,
};
use crate::update::manifest::{
    Artifact, BrowserKind, Decision, Target, VerifiedManifest, evaluate_manifest,
};
use crate::update::package::Package;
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
        match evaluate_manifest(
            fetched.manifest,
            &self.target,
            Some(self.installed),
            floor,
        ) {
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
    pub fn apply_update(&mut self, resp: UpdateResponse, _tx: Option<&mut rune::Tx>) {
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
            UpdateResponse::DownloadDone { purpose: _, result } => {
                let prev = match &self.update.status {
                    UpdateStatus::Downloading { update, .. } => Some(update.clone()),
                    _ => self.update.status.available().cloned(),
                };
                match result {
                    Ok(staged_path) => {
                        if let Some(update) = prev {
                            self.update.status = UpdateStatus::Ready {
                                update,
                                staged_path,
                            };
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
        // In default build RELEASE_KEY is None, so begin_check produces nothing.
        #[cfg(not(feature = "update-test"))]
        {
            assert!(up.begin_check(1_800_000_000).is_none());
            assert!(matches!(up.status, UpdateStatus::Unavailable(_)));
        }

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
}
