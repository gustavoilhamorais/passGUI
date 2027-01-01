//! Size-limited, redirect-restricted HTTPS fetcher for signed release manifests and artifacts.

use crate::update::manifest::{
    Artifact, MAX_MANIFEST_BYTES, ManifestError, SIGNATURE_BYTES, VerifiedManifest, verify_manifest,
};
use crate::update::trust::Trust;
use sha2::{Digest, Sha256};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

pub const GITHUB_RELEASES_BASE: &str = "https://github.com/gustavoilhamorais/passGUI";
pub const RELEASES_PAGE_URL: &str = "https://github.com/gustavoilhamorais/passGUI/releases";
pub const ALLOWED_HOSTS: &[&str] = &[
    "github.com",
    "release-assets.githubusercontent.com",
    "objects.githubusercontent.com",
];
pub const USER_AGENT: &str = "passGUI";
pub const MAX_REDIRECTS: usize = 5;
pub const MANIFEST_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
pub const MANIFEST_TOTAL_TIMEOUT: Duration = Duration::from_secs(30);
pub const ARTIFACT_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const MIN_ARTIFACT_TIMEOUT_SECS: u64 = 60;
const MAX_ARTIFACT_TIMEOUT_SECS: u64 = 30 * 60;
const ARTIFACT_MIN_BYTES_PER_SEC: u64 = 50 * 1024;

static STAGE_SEQ: AtomicU64 = AtomicU64::new(0);

/// Release endpoint configuration. Default builds can only talk to GitHub over HTTPS.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    kind: EndpointKind,
    manifest_timeout: Duration,
    artifact_timeout_override: Option<Duration>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum EndpointKind {
    GitHub,
    #[cfg(feature = "update-test")]
    Loopback {
        port: u16,
    },
}

impl Endpoint {
    pub const fn github() -> Self {
        Self {
            kind: EndpointKind::GitHub,
            manifest_timeout: MANIFEST_TOTAL_TIMEOUT,
            artifact_timeout_override: None,
        }
    }

    /// Active release endpoint for this build.
    ///
    /// Default builds always return [`Endpoint::github`]. `--features update-test` builds read
    /// `PASSGUI_UPDATE_TEST_URL` at compile time and allow only `http://127.0.0.1:<port>/`.
    #[cfg(not(feature = "update-test"))]
    pub fn active() -> Result<Self, FetchError> {
        Ok(Self::github())
    }

    #[cfg(feature = "update-test")]
    pub fn active() -> Result<Self, FetchError> {
        let url = option_env!("PASSGUI_UPDATE_TEST_URL")
            .ok_or_else(|| FetchError::InvalidUrl("PASSGUI_UPDATE_TEST_URL is not set".into()))?;
        Self::loopback(url)
    }

    /// Loopback endpoint (`http://127.0.0.1:<port>/`), available only with
    /// `--features update-test`.
    #[cfg(feature = "update-test")]
    pub fn loopback(url: &str) -> Result<Self, FetchError> {
        let trimmed = url.trim();
        let rest = trimmed.strip_prefix("http://127.0.0.1:").ok_or_else(|| {
            FetchError::InvalidUrl(format!(
                "test update URL must be http://127.0.0.1:<port>/: {trimmed}"
            ))
        })?;
        let (port_str, path) = match rest.split_once('/') {
            Some((p, tail)) => (p, tail),
            None => (rest, ""),
        };
        if !path.is_empty() || port_str.contains('@') {
            return Err(FetchError::InvalidUrl(format!(
                "test update URL must be http://127.0.0.1:<port>/: {trimmed}"
            )));
        }
        let port: u16 = port_str.parse().map_err(|_| {
            FetchError::InvalidUrl(format!("invalid port in test update URL: {trimmed}"))
        })?;
        if port == 0 {
            return Err(FetchError::InvalidUrl(
                "port 0 is invalid in test update URL".into(),
            ));
        }
        Ok(Self {
            kind: EndpointKind::Loopback { port },
            manifest_timeout: MANIFEST_TOTAL_TIMEOUT,
            artifact_timeout_override: None,
        })
    }

    /// Overrides request timeouts (used by component tests so timeout tests finish quickly).
    #[cfg(feature = "update-test")]
    pub fn with_timeouts(mut self, manifest: Duration, artifact: Duration) -> Self {
        self.manifest_timeout = manifest;
        self.artifact_timeout_override = Some(artifact);
        self
    }

    fn base_url(&self) -> String {
        match &self.kind {
            EndpointKind::GitHub => GITHUB_RELEASES_BASE.to_owned(),
            #[cfg(feature = "update-test")]
            EndpointKind::Loopback { port } => format!("http://127.0.0.1:{port}"),
        }
    }

    fn is_loopback(&self) -> bool {
        match &self.kind {
            EndpointKind::GitHub => false,
            #[cfg(feature = "update-test")]
            EndpointKind::Loopback { .. } => true,
        }
    }

    pub fn latest_manifest_url(&self) -> String {
        format!("{}/releases/latest/download/update.json", self.base_url())
    }

    pub fn tag_asset_url(&self, tag: &str, filename: &str) -> String {
        format!("{}/releases/download/{tag}/{filename}", self.base_url())
    }

    /// Validates that `url` is allowed as a request or redirect target for this endpoint.
    pub fn validate_url(&self, url: &str) -> Result<(), FetchError> {
        let trimmed = url.trim();
        let Some((scheme, rest)) = trimmed.split_once("://") else {
            return Err(FetchError::DisallowedRedirect(format!(
                "missing scheme: {trimmed}"
            )));
        };
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        if authority.is_empty() {
            return Err(FetchError::DisallowedRedirect(format!(
                "missing host: {trimmed}"
            )));
        }
        if authority.contains('@') {
            return Err(FetchError::DisallowedRedirect(
                "URL must not contain user info".into(),
            ));
        }

        match &self.kind {
            EndpointKind::GitHub => {
                if !scheme.eq_ignore_ascii_case("https") {
                    return Err(FetchError::DisallowedRedirect(format!(
                        "non-HTTPS scheme refused: {scheme}"
                    )));
                }
                let (host, port) = split_host_port(authority)?;
                if let Some(p) = port
                    && p != 443
                {
                    return Err(FetchError::DisallowedRedirect(format!(
                        "non-default port {p} refused"
                    )));
                }
                let host_lower = host.to_ascii_lowercase();
                if !ALLOWED_HOSTS.contains(&host_lower.as_str()) {
                    return Err(FetchError::DisallowedRedirect(format!(
                        "host {host_lower:?} is not an allowed GitHub release host"
                    )));
                }
                Ok(())
            }
            #[cfg(feature = "update-test")]
            EndpointKind::Loopback { port: allowed_port } => {
                if !scheme.eq_ignore_ascii_case("http") {
                    return Err(FetchError::DisallowedRedirect(format!(
                        "test endpoint requires http://127.0.0.1:{allowed_port}: {trimmed}"
                    )));
                }
                let (host, port) = split_host_port(authority)?;
                if host != "127.0.0.1" || port != Some(*allowed_port) {
                    return Err(FetchError::DisallowedRedirect(format!(
                        "redirect outside http://127.0.0.1:{allowed_port} refused: {trimmed}"
                    )));
                }
                Ok(())
            }
        }
    }
}

fn split_host_port(authority: &str) -> Result<(&str, Option<u16>), FetchError> {
    if authority.starts_with('[') {
        return Err(FetchError::DisallowedRedirect(
            "IPv6 literal host refused".into(),
        ));
    }
    match authority.split_once(':') {
        Some((host, port_str)) => {
            if host.is_empty() || port_str.contains(':') {
                return Err(FetchError::DisallowedRedirect(format!(
                    "malformed authority: {authority}"
                )));
            }
            let port: u16 = port_str
                .parse()
                .map_err(|_| FetchError::DisallowedRedirect(format!("invalid port: {port_str}")))?;
            Ok((host, Some(port)))
        }
        None => Ok((authority, None)),
    }
}

/// Resolves a `Location` header relative to `current_url`.
fn resolve_location(current_url: &str, location: &str) -> Result<String, FetchError> {
    let loc = location.trim();
    if loc.is_empty() {
        return Err(FetchError::DisallowedRedirect(
            "empty redirect Location header".into(),
        ));
    }
    if loc.contains("://") {
        return Ok(loc.to_owned());
    }
    if loc.starts_with("//") {
        return Err(FetchError::DisallowedRedirect(format!(
            "scheme-relative redirect refused: {loc}"
        )));
    }
    let (scheme, rest) = current_url
        .split_once("://")
        .ok_or_else(|| FetchError::DisallowedRedirect("malformed base URL".into()))?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if loc.starts_with('/') {
        Ok(format!("{scheme}://{authority}{loc}"))
    } else {
        let base_path = rest
            .split_once('/')
            .map(|(_, p)| p)
            .unwrap_or("")
            .split(['?', '#'])
            .next()
            .unwrap_or("");
        let dir = match base_path.rsplit_once('/') {
            Some((prefix, _)) => format!("/{prefix}/"),
            None => "/".to_owned(),
        };
        Ok(format!("{scheme}://{authority}{dir}{loc}"))
    }
}

/// Extracts `<tag>` from a `/releases/download/<tag>/update.json` redirect URL.
pub fn extract_release_tag(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let path_and_query = rest.split_once('/')?.1;
    let path = path_and_query.split(['?', '#']).next().unwrap_or("");
    let idx = path.find("releases/download/")?;
    let after = &path[idx + "releases/download/".len()..];
    let (tag, tail) = after.split_once('/')?;
    if tag.is_empty() || tail != "update.json" || tag.contains("..") {
        return None;
    }
    Some(tag.to_owned())
}

/// Computes the artifact download timeout: 60 s + size / 50 KiB/s, capped at 30 min.
pub fn artifact_timeout(size: u64) -> Duration {
    let transfer = size / ARTIFACT_MIN_BYTES_PER_SEC;
    let secs = MIN_ARTIFACT_TIMEOUT_SECS
        .saturating_add(transfer)
        .min(MAX_ARTIFACT_TIMEOUT_SECS);
    Duration::from_secs(secs)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FetchError {
    InvalidUrl(String),
    DisallowedRedirect(String),
    TooManyRedirects,
    Http(u16),
    Timeout,
    Network(String),
    MissingTag,
    TagMismatch { tag: String, version: String },
    TooLarge { limit: u64 },
    SizeMismatch { expected: u64, actual: u64 },
    HashMismatch,
    Manifest(ManifestError),
    Io(String),
    Cancelled,
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidUrl(e) => write!(f, "Invalid update address: {e}"),
            Self::DisallowedRedirect(e) => write!(f, "Refused unsafe redirect: {e}"),
            Self::TooManyRedirects => {
                write!(
                    f,
                    "Update server redirected more than {MAX_REDIRECTS} times."
                )
            }
            Self::Http(code) => write!(f, "Update server answered HTTP {code}."),
            Self::Timeout => f.write_str("Update request timed out."),
            Self::Network(e) => write!(f, "Network error while checking for updates: {e}"),
            Self::MissingTag => {
                f.write_str("Could not determine the release tag from GitHub's redirect.")
            }
            Self::TagMismatch { tag, version } => write!(
                f,
                "Release tag {tag:?} does not match signed version v{version}."
            ),
            Self::TooLarge { limit } => {
                write!(f, "Update file exceeded expected size ({limit} bytes).")
            }
            Self::SizeMismatch { expected, actual } => write!(
                f,
                "Downloaded file length ({actual} bytes) did not match signed size ({expected} bytes)."
            ),
            Self::HashMismatch => {
                f.write_str("Downloaded file SHA-256 did not match the signed manifest.")
            }
            Self::Manifest(e) => fmt::Display::fmt(e, f),
            Self::Io(e) => write!(f, "File error while staging update: {e}"),
            Self::Cancelled => f.write_str("Update download cancelled."),
        }
    }
}

impl std::error::Error for FetchError {}

impl From<ManifestError> for FetchError {
    fn from(e: ManifestError) -> Self {
        Self::Manifest(e)
    }
}

fn build_agent(endpoint: &Endpoint, connect: Duration, total: Duration) -> ureq::Agent {
    let mut cfg = ureq::Agent::config_builder()
        .tls_config(crate::net::tls_config())
        .https_only(!endpoint.is_loopback())
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_connect(Some(connect.min(total)))
        .timeout_global(Some(total))
        .user_agent(USER_AGENT);
    if endpoint.is_loopback() {
        cfg = cfg.proxy(None);
    }
    cfg.build().new_agent()
}

fn map_ureq_error(err: ureq::Error) -> FetchError {
    match err {
        ureq::Error::Timeout(_) => FetchError::Timeout,
        ureq::Error::Io(e)
            if matches!(
                e.kind(),
                io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
            ) =>
        {
            FetchError::Timeout
        }
        other => FetchError::Network(other.to_string()),
    }
}

struct HopResponse {
    response: ureq::http::Response<ureq::Body>,
    first_redirect: Option<String>,
}

/// Performs GET following at most `MAX_REDIRECTS` hops manually, validating every hop URL with
/// [`Endpoint::validate_url`].
fn get_following_redirects(
    endpoint: &Endpoint,
    start_url: &str,
    connect: Duration,
    total: Duration,
    cancel: &AtomicBool,
) -> Result<HopResponse, FetchError> {
    endpoint.validate_url(start_url)?;
    let agent = build_agent(endpoint, connect, total);
    let mut current = start_url.to_owned();
    let mut first_redirect: Option<String> = None;

    for hop in 0..=MAX_REDIRECTS {
        if cancel.load(Ordering::Relaxed) {
            return Err(FetchError::Cancelled);
        }
        let resp = agent.get(&current).call().map_err(map_ureq_error)?;
        let status = resp.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            if hop == MAX_REDIRECTS {
                return Err(FetchError::TooManyRedirects);
            }
            let location = resp
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| {
                    FetchError::DisallowedRedirect("redirect missing Location header".into())
                })?;
            let next = resolve_location(&current, location)?;
            endpoint.validate_url(&next)?;
            if first_redirect.is_none() {
                first_redirect = Some(next.clone());
            }
            current = next;
            continue;
        }
        if status != 200 {
            return Err(FetchError::Http(status));
        }
        return Ok(HopResponse {
            response: resp,
            first_redirect,
        });
    }
    Err(FetchError::TooManyRedirects)
}

fn read_bounded(
    mut reader: impl Read,
    max_bytes: usize,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, FetchError> {
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(FetchError::Cancelled);
        }
        match reader.read(&mut buf) {
            Ok(0) => return Ok(out),
            Ok(n) => {
                if out.len() + n > max_bytes {
                    return Err(FetchError::TooLarge {
                        limit: max_bytes as u64,
                    });
                }
                out.extend_from_slice(&buf[..n]);
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) =>
            {
                return Err(FetchError::Timeout);
            }
            Err(e) => return Err(FetchError::Network(e.to_string())),
        }
    }
}

/// Verified manifest fetched from `endpoint` together with the release tag it was pinned to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FetchedManifest {
    pub tag: String,
    pub manifest: VerifiedManifest,
}

/// Fetches `update.json` from `/releases/latest/download/update.json`, pins the release tag from
/// the first redirect, fetches `update.json.sig` from that exact tag, verifies the signature and
/// manifest fields against `trust` and `now_unix`, and verifies `tag == "v<version>"`.
pub fn fetch_verified_manifest(
    endpoint: &Endpoint,
    trust: &Trust,
    now_unix: u64,
    cancel: &AtomicBool,
) -> Result<FetchedManifest, FetchError> {
    let manifest_url = endpoint.latest_manifest_url();
    let manifest_hop = get_following_redirects(
        endpoint,
        &manifest_url,
        MANIFEST_CONNECT_TIMEOUT,
        endpoint.manifest_timeout,
        cancel,
    )?;
    let tag = manifest_hop
        .first_redirect
        .as_deref()
        .and_then(extract_release_tag)
        .ok_or(FetchError::MissingTag)?;
    let manifest_bytes = read_bounded(
        manifest_hop.response.into_body().into_reader(),
        MAX_MANIFEST_BYTES,
        cancel,
    )?;

    let sig_url = endpoint.tag_asset_url(&tag, "update.json.sig");
    let sig_hop = get_following_redirects(
        endpoint,
        &sig_url,
        MANIFEST_CONNECT_TIMEOUT,
        endpoint.manifest_timeout,
        cancel,
    )?;
    let sig_bytes = read_bounded(
        sig_hop.response.into_body().into_reader(),
        SIGNATURE_BYTES,
        cancel,
    )?;

    let manifest = verify_manifest(&manifest_bytes, &sig_bytes, trust, now_unix)?;
    let expected_tag = format!("v{}", manifest.version);
    if tag != expected_tag {
        return Err(FetchError::TagMismatch {
            tag,
            version: manifest.version.to_string(),
        });
    }

    Ok(FetchedManifest { tag, manifest })
}

/// Downloads `artifact` from `tag` into a private hidden temp file inside `staging_dir`
/// (`create_new`, mode `0600`), verifies exact length (stopping one byte past `artifact.size`)
/// and streaming SHA-256, syncs the file, and returns its path.
///
/// On any failure (network, timeout, size mismatch, hash mismatch, or cancel), the partial file
/// is removed before returning.
pub fn download_verified_artifact(
    endpoint: &Endpoint,
    tag: &str,
    artifact: &Artifact,
    staging_dir: &Path,
    staging_prefix: &str,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(u64, u64),
) -> Result<PathBuf, FetchError> {
    let url = endpoint.tag_asset_url(tag, &artifact.file);
    let total_timeout = endpoint
        .artifact_timeout_override
        .unwrap_or_else(|| artifact_timeout(artifact.size));

    let hop = get_following_redirects(
        endpoint,
        &url,
        ARTIFACT_CONNECT_TIMEOUT,
        total_timeout,
        cancel,
    )?;

    let seq = STAGE_SEQ.fetch_add(1, Ordering::Relaxed);
    let staged_path = staging_dir.join(format!(
        ".{staging_prefix}.staging.{}.{seq}",
        std::process::id()
    ));

    let mut file = open_private_new(&staged_path)?;

    let result = (|| -> Result<(), FetchError> {
        let mut reader = hop.response.into_body().into_reader();
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 32 * 1024];
        let mut downloaded: u64 = 0;

        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(FetchError::Cancelled);
            }
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    let next_total = downloaded.saturating_add(n as u64);
                    if next_total > artifact.size {
                        return Err(FetchError::TooLarge {
                            limit: artifact.size,
                        });
                    }
                    file.write_all(&buf[..n])
                        .map_err(|e| FetchError::Io(e.to_string()))?;
                    hasher.update(&buf[..n]);
                    downloaded = next_total;
                    on_progress(downloaded, artifact.size);
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                    ) =>
                {
                    return Err(FetchError::Timeout);
                }
                Err(e) => return Err(FetchError::Network(e.to_string())),
            }
        }

        if downloaded != artifact.size {
            return Err(FetchError::SizeMismatch {
                expected: artifact.size,
                actual: downloaded,
            });
        }

        let digest: [u8; 32] = hasher.finalize().into();
        if digest != artifact.sha256 {
            return Err(FetchError::HashMismatch);
        }

        file.sync_all().map_err(|e| FetchError::Io(e.to_string()))?;
        Ok(())
    })();

    drop(file);
    if let Err(err) = result {
        let _ = fs::remove_file(&staged_path);
        return Err(err);
    }

    Ok(staged_path)
}

fn open_private_new(path: &Path) -> Result<File, FetchError> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let file = opts
        .open(path)
        .map_err(|e| FetchError::Io(format!("creating {}: {e}", path.display())))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600))
            .map_err(|e| {
                let _ = fs::remove_file(path);
                FetchError::Io(format!("setting mode 0600 on {}: {e}", path.display()))
            })?;
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn github_redirect_rule_allows_only_exact_https_github_hosts_on_default_port() {
        let ep = Endpoint::github();

        for ok in [
            "https://github.com/gustavoilhamorais/passGUI/releases/latest/download/update.json",
            "https://github.com:443/gustavoilhamorais/passGUI/releases/download/v0.4.2/update.json",
            "https://release-assets.githubusercontent.com/github-production-release-asset/123",
            "https://objects.githubusercontent.com/github-production-release-asset/123",
            "HTTPS://GITHUB.COM/gustavoilhamorais/passGUI/releases/download/v0.4.2/update.json",
        ] {
            assert!(ep.validate_url(ok).is_ok(), "should allow {ok}");
        }

        for bad in [
            "http://github.com/gustavoilhamorais/passGUI/releases/latest/download/update.json",
            "http://127.0.0.1:8765/releases/latest/download/update.json",
            "https://127.0.0.1/releases/latest/download/update.json",
            "http://localhost:8765/releases/latest/download/update.json",
            "https://localhost/releases/latest/download/update.json",
            "https://github.com:8443/gustavoilhamorais/passGUI/releases/latest/download/update.json",
            "https://github.com:80/gustavoilhamorais/passGUI/releases/latest/download/update.json",
            "https://user:pass@github.com/gustavoilhamorais/passGUI/releases/latest/download/update.json",
            "https://user@github.com/gustavoilhamorais/passGUI/releases/latest/download/update.json",
            "https://github.com.evil.example/update.json",
            "https://evilgithub.com/update.json",
            "https://sub.github.com/update.json",
            "https://[::1]/update.json",
            "file:///etc/passwd",
        ] {
            assert!(
                ep.validate_url(bad).is_err(),
                "must refuse disallowed URL {bad}"
            );
        }
    }

    #[test]
    fn extracts_release_tag_from_redirect_url() {
        assert_eq!(
            extract_release_tag(
                "https://github.com/gustavoilhamorais/passGUI/releases/download/v0.4.2/update.json"
            )
            .as_deref(),
            Some("v0.4.2")
        );
        assert_eq!(
            extract_release_tag("http://127.0.0.1:8765/releases/download/v0.4.2/update.json")
                .as_deref(),
            Some("v0.4.2")
        );
        assert_eq!(
            extract_release_tag(
                "https://github.com/gustavoilhamorais/passGUI/releases/latest/download/update.json"
            ),
            None
        );
        assert_eq!(
            extract_release_tag("https://github.com/releases/download/../update.json"),
            None
        );
    }

    #[test]
    fn artifact_timeout_scales_with_size_and_caps_at_30_min() {
        assert_eq!(artifact_timeout(0), Duration::from_secs(60));
        assert_eq!(artifact_timeout(50 * 1024 * 10), Duration::from_secs(70));
        assert_eq!(
            artifact_timeout(512 * 1024 * 1024),
            Duration::from_secs(30 * 60)
        );
    }
}
