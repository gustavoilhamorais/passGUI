//! Pure signed manifest verification and update decision logic.
//!
//! No I/O and no system clock: callers supply raw bytes, signature, trust key, target, installed
//! version, anti-replay floor, and current Unix timestamp.

use crate::update::package::Package;
use crate::update::trust::Trust;
use crate::update::version::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::io::Read;
use std::path::Path;

pub const MAX_MANIFEST_BYTES: usize = 64 * 1024;
pub const SIGNATURE_BYTES: usize = 64;
pub const MAX_ARTIFACT_BYTES: u64 = 512 * 1024 * 1024;
pub const SCHEMA_VERSION: u32 = 1;
pub const PRODUCT_NAME: &str = "passgui";

/// Target browser for extension artifacts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BrowserKind {
    Chromium,
    Firefox,
}

impl BrowserKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Chromium => "chromium",
            Self::Firefox => "firefox",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "chromium" => Some(Self::Chromium),
            "firefox" => Some(Self::Firefox),
            _ => None,
        }
    }
}

/// Which deliverable is being checked for updates.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    App {
        package: Package,
        os: String,
        arch: String,
    },
    Extension {
        browser: BrowserKind,
    },
}

impl Target {
    pub fn current_app() -> Self {
        Self::App {
            package: Package::current(),
            os: std::env::consts::OS.to_owned(),
            arch: std::env::consts::ARCH.to_owned(),
        }
    }

    /// Stable key for per-target anti-replay floors in `updates.json`.
    pub fn state_key(&self) -> String {
        match self {
            Self::App { package, os, arch } => format!("app:{}:{os}:{arch}", package.as_str()),
            Self::Extension { browser } => format!("extension:{}", browser.as_str()),
        }
    }
}

/// Artifact format listed in `update.json`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ArtifactKind {
    AppImage,
    Deb,
    Dmg,
    Extension,
}

impl ArtifactKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AppImage => "appimage",
            Self::Deb => "deb",
            Self::Dmg => "dmg",
            Self::Extension => "extension",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Artifact {
    pub kind: ArtifactKind,
    pub os: Option<String>,
    pub arch: Option<String>,
    pub browser: Option<BrowserKind>,
    pub file: String,
    pub size: u64,
    pub sha256: [u8; 32],
    pub sha256_hex: String,
}

impl Artifact {
    pub fn matches(&self, target: &Target) -> bool {
        match target {
            Target::App { package, os, arch } => {
                let kind_ok = match (package, self.kind) {
                    (Package::AppImage, ArtifactKind::AppImage) => true,
                    (Package::Deb, ArtifactKind::Deb) => true,
                    (Package::Dmg, ArtifactKind::Dmg) => true,
                    _ => false,
                };
                if !kind_ok {
                    return false;
                }
                if self.os.as_deref() != Some(os.as_str()) {
                    return false;
                }
                match (self.kind, self.arch.as_deref()) {
                    (ArtifactKind::Dmg, Some("universal")) if os == "macos" => {
                        arch == "aarch64" || arch == "x86_64"
                    }
                    (_, Some(a)) => a == arch,
                    _ => false,
                }
            }
            Target::Extension { browser } => {
                self.kind == ArtifactKind::Extension && self.browser == Some(*browser)
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedManifest {
    pub schema: u32,
    pub product: String,
    pub version: Version,
    pub commit: String,
    pub expires: u64,
    pub artifacts: Vec<Artifact>,
}

impl VerifiedManifest {
    pub fn artifact_for(&self, target: &Target) -> Option<&Artifact> {
        self.artifacts.iter().find(|a| a.matches(target))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    /// A verified newer release is available. `artifact` is `None` for `Package::Source` (which
    /// rebuilds `manifest.commit` manually).
    Available {
        manifest: VerifiedManifest,
        artifact: Option<Artifact>,
    },
    /// Verified manifest is at or above `floor`, and not newer than `installed`.
    UpToDate { manifest: VerifiedManifest },
    /// Verified manifest has no artifact entry for this packaged target (e.g. DMG omitted).
    NoTarget { manifest: VerifiedManifest },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ManifestError {
    TooLarge,
    BadSignature,
    InvalidJson(String),
    UnsupportedSchema(u32),
    WrongProduct(String),
    Expired { expires: u64, now: u64 },
    InvalidVersion(String),
    InvalidCommit(String),
    InvalidArtifact(String),
    DuplicateTarget(String),
    Replay { manifest: Version, floor: Version },
}

impl fmt::Display for ManifestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge => write!(f, "Update manifest exceeds {MAX_MANIFEST_BYTES} bytes."),
            Self::BadSignature => f.write_str("Update manifest signature verification failed."),
            Self::InvalidJson(e) => write!(f, "Update manifest is not valid JSON: {e}"),
            Self::UnsupportedSchema(s) => {
                write!(f, "Unsupported update manifest schema version {s}.")
            }
            Self::WrongProduct(p) => write!(f, "Update manifest is for another product ({p})."),
            Self::Expired { .. } => f.write_str("Update manifest has expired."),
            Self::InvalidVersion(v) => write!(f, "Invalid release version in manifest: {v}"),
            Self::InvalidCommit(c) => write!(f, "Invalid commit hash in manifest: {c}"),
            Self::InvalidArtifact(why) => write!(f, "Invalid artifact entry in manifest: {why}"),
            Self::DuplicateTarget(t) => write!(f, "Duplicate artifact target in manifest: {t}"),
            Self::Replay { manifest, floor } => write!(
                f,
                "Refused older update manifest {manifest} (already verified {floor})."
            ),
        }
    }
}

impl std::error::Error for ManifestError {}

#[derive(Deserialize)]
struct RawManifest {
    schema: u32,
    product: String,
    version: String,
    commit: String,
    expires: u64,
    artifacts: Vec<RawArtifact>,
}

#[derive(Deserialize)]
struct RawArtifact {
    kind: String,
    #[serde(default)]
    os: Option<String>,
    #[serde(default)]
    arch: Option<String>,
    #[serde(default)]
    browser: Option<String>,
    file: String,
    size: u64,
    sha256: String,
}

/// Derives the exact expected filename for a given artifact kind, version, and arch/browser.
pub fn expected_filename(
    kind: ArtifactKind,
    version: Version,
    arch: Option<&str>,
    browser: Option<BrowserKind>,
) -> Option<String> {
    match kind {
        ArtifactKind::AppImage => {
            let arch = arch?;
            match arch {
                "x86_64" | "aarch64" => Some(format!("passGUI-{version}-{arch}.AppImage")),
                _ => None,
            }
        }
        ArtifactKind::Deb => {
            let dpkg_arch = match arch? {
                "x86_64" => "amd64",
                "aarch64" => "arm64",
                _ => return None,
            };
            Some(format!("passgui_{version}_{dpkg_arch}.deb"))
        }
        ArtifactKind::Dmg => {
            let dmg_arch = match arch? {
                "aarch64" => "arm64",
                "x86_64" => "x86_64",
                "universal" => "universal",
                _ => return None,
            };
            Some(format!("passGUI-{version}-{dmg_arch}.dmg"))
        }
        ArtifactKind::Extension => {
            let browser = browser?;
            Some(format!(
                "passgui-extension-{}-{version}.zip",
                browser.as_str()
            ))
        }
    }
}

fn is_lower_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn decode_sha256(hex: &str) -> Option<[u8; 32]> {
    if !is_lower_hex(hex, 64) {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

/// Verifies `manifest_bytes` against `sig_bytes` and `trust`, parses and validates every field in
/// strict order:
/// 1. size limit
/// 2. Ed25519 `verify_strict` over raw bytes (before any JSON parsing)
/// 3. JSON parse (ignoring unknown fields)
/// 4. schema and product
/// 5. expiry (`now_unix < expires`)
/// 6. version and commit
/// 7. artifact validation and duplicate-target checks
pub fn verify_manifest(
    manifest_bytes: &[u8],
    sig_bytes: &[u8],
    trust: &Trust,
    now_unix: u64,
) -> Result<VerifiedManifest, ManifestError> {
    // 1. Size limit
    if manifest_bytes.is_empty() || manifest_bytes.len() > MAX_MANIFEST_BYTES {
        return Err(ManifestError::TooLarge);
    }

    // 2. Signature verification BEFORE parsing
    if sig_bytes.len() != SIGNATURE_BYTES || !trust.verify_strict(manifest_bytes, sig_bytes) {
        return Err(ManifestError::BadSignature);
    }

    // 3. Parse JSON
    let raw: RawManifest = serde_json::from_slice(manifest_bytes)
        .map_err(|e| ManifestError::InvalidJson(e.to_string()))?;

    // 4. Schema and product
    if raw.schema != SCHEMA_VERSION {
        return Err(ManifestError::UnsupportedSchema(raw.schema));
    }
    if raw.product != PRODUCT_NAME {
        return Err(ManifestError::WrongProduct(raw.product));
    }

    // 5. Expiry (expiring this second is expired)
    if now_unix >= raw.expires {
        return Err(ManifestError::Expired {
            expires: raw.expires,
            now: now_unix,
        });
    }

    // 6. Version and commit
    let version: Version = raw
        .version
        .parse()
        .map_err(|_| ManifestError::InvalidVersion(raw.version.clone()))?;
    if !is_lower_hex(&raw.commit, 40) {
        return Err(ManifestError::InvalidCommit(raw.commit));
    }

    // 7. Artifacts
    let mut artifacts = Vec::with_capacity(raw.artifacts.len());
    let mut seen_targets: HashSet<String> = HashSet::new();
    let mut dmg_has_universal = false;
    let mut dmg_has_specific = false;

    for a in raw.artifacts {
        let kind = match a.kind.as_str() {
            "appimage" => ArtifactKind::AppImage,
            "deb" => ArtifactKind::Deb,
            "dmg" => ArtifactKind::Dmg,
            "extension" => ArtifactKind::Extension,
            other => {
                return Err(ManifestError::InvalidArtifact(format!(
                    "unknown kind {other:?}"
                )));
            }
        };

        let (os, arch, browser, target_key) = match kind {
            ArtifactKind::AppImage | ArtifactKind::Deb => {
                if a.browser.is_some() {
                    return Err(ManifestError::InvalidArtifact(
                        "unexpected browser field on app artifact".into(),
                    ));
                }
                let os = a.os.filter(|o| o == "linux").ok_or_else(|| {
                    ManifestError::InvalidArtifact("expected os \"linux\"".into())
                })?;
                let arch = a
                    .arch
                    .filter(|ar| ar == "x86_64" || ar == "aarch64")
                    .ok_or_else(|| {
                        ManifestError::InvalidArtifact(
                            "expected arch \"x86_64\" or \"aarch64\"".into(),
                        )
                    })?;
                let key = format!("{}:{os}:{arch}", kind.as_str());
                (Some(os), Some(arch), None, key)
            }
            ArtifactKind::Dmg => {
                if a.browser.is_some() {
                    return Err(ManifestError::InvalidArtifact(
                        "unexpected browser field on dmg artifact".into(),
                    ));
                }
                let os = a.os.filter(|o| o == "macos").ok_or_else(|| {
                    ManifestError::InvalidArtifact("expected os \"macos\"".into())
                })?;
                let arch = a
                    .arch
                    .filter(|ar| ar == "aarch64" || ar == "x86_64" || ar == "universal")
                    .ok_or_else(|| {
                        ManifestError::InvalidArtifact(
                            "expected arch \"aarch64\", \"x86_64\", or \"universal\"".into(),
                        )
                    })?;
                if arch == "universal" {
                    dmg_has_universal = true;
                } else {
                    dmg_has_specific = true;
                }
                let key = format!("dmg:{os}:{arch}");
                (Some(os), Some(arch), None, key)
            }
            ArtifactKind::Extension => {
                if a.os.is_some() || a.arch.is_some() {
                    return Err(ManifestError::InvalidArtifact(
                        "unexpected os/arch field on extension artifact".into(),
                    ));
                }
                let browser_str = a.browser.as_deref().ok_or_else(|| {
                    ManifestError::InvalidArtifact("extension artifact missing browser".into())
                })?;
                let browser = BrowserKind::parse(browser_str).ok_or_else(|| {
                    ManifestError::InvalidArtifact(format!("unknown browser {browser_str:?}"))
                })?;
                let key = format!("extension:{}", browser.as_str());
                (None, None, Some(browser), key)
            }
        };

        if !seen_targets.insert(target_key.clone()) {
            return Err(ManifestError::DuplicateTarget(target_key));
        }
        if dmg_has_universal && dmg_has_specific {
            return Err(ManifestError::DuplicateTarget(
                "dmg:macos (universal overlaps architecture-specific entry)".into(),
            ));
        }

        let expected = expected_filename(kind, version, arch.as_deref(), browser)
            .ok_or_else(|| ManifestError::InvalidArtifact("cannot derive filename".into()))?;
        if a.file != expected {
            return Err(ManifestError::InvalidArtifact(format!(
                "filename {:?} does not match expected {:?}",
                a.file, expected
            )));
        }

        if a.size == 0 || a.size > MAX_ARTIFACT_BYTES {
            return Err(ManifestError::InvalidArtifact(format!(
                "artifact size {} out of bounds (1..={MAX_ARTIFACT_BYTES})",
                a.size
            )));
        }

        let sha256 = decode_sha256(&a.sha256).ok_or_else(|| {
            ManifestError::InvalidArtifact(format!("invalid sha256 {:?}", a.sha256))
        })?;

        artifacts.push(Artifact {
            kind,
            os,
            arch,
            browser,
            file: a.file,
            size: a.size,
            sha256,
            sha256_hex: a.sha256,
        });
    }

    Ok(VerifiedManifest {
        schema: raw.schema,
        product: raw.product,
        version,
        commit: raw.commit,
        expires: raw.expires,
        artifacts,
    })
}

/// Evaluates a verified manifest against `target`, `installed` version (optional for extensions
/// whose version wasn't reported), and the persisted anti-replay `floor`.
pub fn evaluate_manifest(
    manifest: VerifiedManifest,
    target: &Target,
    installed: Option<Version>,
    floor: Option<Version>,
) -> Result<Decision, ManifestError> {
    if let Some(floor) = floor
        && manifest.version < floor
    {
        return Err(ManifestError::Replay {
            manifest: manifest.version,
            floor,
        });
    }

    let artifact = match target {
        Target::App {
            package: Package::Source,
            ..
        } => None,
        _ => match manifest.artifact_for(target).cloned() {
            Some(art) => Some(art),
            None => return Ok(Decision::NoTarget { manifest }),
        },
    };

    if let Some(inst) = installed
        && manifest.version <= inst
    {
        return Ok(Decision::UpToDate { manifest });
    }

    Ok(Decision::Available { manifest, artifact })
}

/// End-to-end pure verification + decision entry point.
#[allow(clippy::too_many_arguments)]
pub fn verify_and_decide(
    manifest_bytes: &[u8],
    sig_bytes: &[u8],
    trust: &Trust,
    target: &Target,
    installed: Option<Version>,
    floor: Option<Version>,
    now_unix: u64,
) -> Result<Decision, ManifestError> {
    let manifest = verify_manifest(manifest_bytes, sig_bytes, trust, now_unix)?;
    evaluate_manifest(manifest, target, installed, floor)
}

/// Verifies a local release directory (`<dir>/update.json`, `<dir>/update.json.sig`, and every
/// artifact listed in the manifest) using passGUI's own verification code (`--verify-release`).
pub fn verify_release_dir(
    dir: &Path,
    trust: &Trust,
    now_unix: u64,
) -> Result<VerifiedManifest, String> {
    let manifest_path = dir.join("update.json");
    let sig_path = dir.join("update.json.sig");

    let manifest_bytes = fs::read(&manifest_path)
        .map_err(|e| format!("reading {}: {e}", manifest_path.display()))?;
    let sig_bytes =
        fs::read(&sig_path).map_err(|e| format!("reading {}: {e}", sig_path.display()))?;

    let manifest =
        verify_manifest(&manifest_bytes, &sig_bytes, trust, now_unix).map_err(|e| e.to_string())?;

    if manifest.artifacts.is_empty() {
        return Err("update.json lists no artifacts".into());
    }

    for art in &manifest.artifacts {
        let path = dir.join(&art.file);
        let meta = fs::symlink_metadata(&path)
            .map_err(|e| format!("artifact {} missing: {e}", path.display()))?;
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            return Err(format!(
                "artifact {} must be a regular file",
                path.display()
            ));
        }
        if meta.len() != art.size {
            return Err(format!(
                "artifact {} size mismatch: on disk {}, manifest {}",
                art.file,
                meta.len(),
                art.size
            ));
        }
        let mut f =
            fs::File::open(&path).map_err(|e| format!("opening {}: {e}", path.display()))?;
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = f
                .read(&mut buf)
                .map_err(|e| format!("reading {}: {e}", path.display()))?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        let actual: [u8; 32] = hasher.finalize().into();
        if actual != art.sha256 {
            return Err(format!(
                "artifact {} SHA-256 mismatch against signed manifest",
                art.file
            ));
        }
    }

    Ok(manifest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    use serde_json::{Value, json};

    const NOW: u64 = 1_800_000_000;
    const EXPIRES: u64 = NOW + 86_400 * 90;
    const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
    const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn gen_keypair() -> (SigningKey, Trust) {
        let mut seed = [0u8; 32];
        getrandom::fill(&mut seed).unwrap();
        let sk = SigningKey::from_bytes(&seed);
        let trust = Trust::for_unit_test(sk.verifying_key().to_bytes()).unwrap();
        (sk, trust)
    }

    fn sign(sk: &SigningKey, bytes: &[u8]) -> Vec<u8> {
        sk.sign(bytes).to_bytes().to_vec()
    }

    fn sample_manifest_json(version: &str) -> Value {
        json!({
            "schema": 1,
            "product": "passgui",
            "version": version,
            "commit": COMMIT,
            "expires": EXPIRES,
            "future_field": "ignored",
            "artifacts": [
                {
                    "kind": "appimage",
                    "os": "linux",
                    "arch": "x86_64",
                    "file": format!("passGUI-{version}-x86_64.AppImage"),
                    "size": 16_239_096,
                    "sha256": SHA
                },
                {
                    "kind": "deb",
                    "os": "linux",
                    "arch": "x86_64",
                    "file": format!("passgui_{version}_amd64.deb"),
                    "size": 8_000_000,
                    "sha256": SHA
                },
                {
                    "kind": "extension",
                    "browser": "chromium",
                    "file": format!("passgui-extension-chromium-{version}.zip"),
                    "size": 35_040,
                    "sha256": SHA
                }
            ]
        })
    }

    fn linux_appimage() -> Target {
        Target::App {
            package: Package::AppImage,
            os: "linux".into(),
            arch: "x86_64".into(),
        }
    }

    #[test]
    fn valid_manifest_is_accepted_and_tampering_refused() {
        let (sk, trust) = gen_keypair();
        let bytes = serde_json::to_vec(&sample_manifest_json("0.4.2")).unwrap();
        let sig = sign(&sk, &bytes);

        let dec = verify_and_decide(
            &bytes,
            &sig,
            &trust,
            &linux_appimage(),
            Some(Version::new(0, 4, 1)),
            None,
            NOW,
        )
        .unwrap();
        match dec {
            Decision::Available { manifest, artifact } => {
                assert_eq!(manifest.version, Version::new(0, 4, 2));
                assert_eq!(artifact.unwrap().file, "passGUI-0.4.2-x86_64.AppImage");
            }
            other => panic!("unexpected decision: {other:?}"),
        }

        // One changed byte in manifest
        let mut bad_bytes = bytes.clone();
        bad_bytes[10] ^= 0x01;
        assert_eq!(
            verify_manifest(&bad_bytes, &sig, &trust, NOW),
            Err(ManifestError::BadSignature)
        );

        // Changed signature
        let mut bad_sig = sig.clone();
        bad_sig[0] ^= 0x80;
        assert_eq!(
            verify_manifest(&bytes, &bad_sig, &trust, NOW),
            Err(ManifestError::BadSignature)
        );

        // Short signature
        assert_eq!(
            verify_manifest(&bytes, &sig[..63], &trust, NOW),
            Err(ManifestError::BadSignature)
        );

        // Long signature
        let mut long_sig = sig.clone();
        long_sig.push(0);
        assert_eq!(
            verify_manifest(&bytes, &long_sig, &trust, NOW),
            Err(ManifestError::BadSignature)
        );

        // Another key
        let (_other_sk, other_trust) = gen_keypair();
        assert_eq!(
            verify_manifest(&bytes, &sig, &other_trust, NOW),
            Err(ManifestError::BadSignature)
        );
    }

    #[test]
    fn signature_checked_before_json_parsing() {
        let (sk, trust) = gen_keypair();
        let garbage = b"not valid json {{{";

        // Valid signature over bad JSON -> InvalidJson
        let valid_sig = sign(&sk, garbage);
        assert!(matches!(
            verify_manifest(garbage, &valid_sig, &trust, NOW),
            Err(ManifestError::InvalidJson(_))
        ));

        // Invalid signature over bad JSON -> BadSignature (parsing never happened first)
        let mut bad_sig = valid_sig;
        bad_sig[5] ^= 1;
        assert_eq!(
            verify_manifest(garbage, &bad_sig, &trust, NOW),
            Err(ManifestError::BadSignature)
        );
    }

    #[test]
    fn size_limit_and_expiry_rules() {
        let (sk, trust) = gen_keypair();

        // Oversized manifest refused before signature
        let big = vec![b' '; MAX_MANIFEST_BYTES + 1];
        let sig = sign(&sk, &big);
        assert_eq!(
            verify_manifest(&big, &sig, &trust, NOW),
            Err(ManifestError::TooLarge)
        );

        // Expired and expiring this second
        let bytes = serde_json::to_vec(&sample_manifest_json("0.4.2")).unwrap();
        let sig = sign(&sk, &bytes);
        assert!(verify_manifest(&bytes, &sig, &trust, EXPIRES - 1).is_ok());
        assert_eq!(
            verify_manifest(&bytes, &sig, &trust, EXPIRES),
            Err(ManifestError::Expired {
                expires: EXPIRES,
                now: EXPIRES,
            })
        );
        assert_eq!(
            verify_manifest(&bytes, &sig, &trust, EXPIRES + 1),
            Err(ManifestError::Expired {
                expires: EXPIRES,
                now: EXPIRES + 1,
            })
        );
    }

    #[test]
    fn wrong_product_schema_os_arch_format_browser() {
        let (sk, trust) = gen_keypair();

        // Wrong schema
        let mut m = sample_manifest_json("0.4.2");
        m["schema"] = json!(2);
        let b = serde_json::to_vec(&m).unwrap();
        assert_eq!(
            verify_manifest(&b, &sign(&sk, &b), &trust, NOW),
            Err(ManifestError::UnsupportedSchema(2))
        );

        // Wrong product
        let mut m = sample_manifest_json("0.4.2");
        m["product"] = json!("other-app");
        let b = serde_json::to_vec(&m).unwrap();
        assert_eq!(
            verify_manifest(&b, &sign(&sk, &b), &trust, NOW),
            Err(ManifestError::WrongProduct("other-app".into()))
        );

        // Wrong OS on appimage
        let mut m = sample_manifest_json("0.4.2");
        m["artifacts"][0]["os"] = json!("windows");
        let b = serde_json::to_vec(&m).unwrap();
        assert!(matches!(
            verify_manifest(&b, &sign(&sk, &b), &trust, NOW),
            Err(ManifestError::InvalidArtifact(_))
        ));

        // Wrong arch
        let mut m = sample_manifest_json("0.4.2");
        m["artifacts"][0]["arch"] = json!("mips");
        let b = serde_json::to_vec(&m).unwrap();
        assert!(matches!(
            verify_manifest(&b, &sign(&sk, &b), &trust, NOW),
            Err(ManifestError::InvalidArtifact(_))
        ));

        // Unknown format
        let mut m = sample_manifest_json("0.4.2");
        m["artifacts"][0]["kind"] = json!("rpm");
        let b = serde_json::to_vec(&m).unwrap();
        assert!(matches!(
            verify_manifest(&b, &sign(&sk, &b), &trust, NOW),
            Err(ManifestError::InvalidArtifact(_))
        ));

        // Unknown browser
        let mut m = sample_manifest_json("0.4.2");
        m["artifacts"][2]["browser"] = json!("safari");
        let b = serde_json::to_vec(&m).unwrap();
        assert!(matches!(
            verify_manifest(&b, &sign(&sk, &b), &trust, NOW),
            Err(ManifestError::InvalidArtifact(_))
        ));

        // Valid manifest queried for missing target (e.g. aarch64, macOS dmg, firefox) -> NoTarget
        let b = serde_json::to_vec(&sample_manifest_json("0.4.2")).unwrap();
        let s = sign(&sk, &b);
        for missing in [
            Target::App {
                package: Package::AppImage,
                os: "linux".into(),
                arch: "aarch64".into(),
            },
            Target::App {
                package: Package::Dmg,
                os: "macos".into(),
                arch: "aarch64".into(),
            },
            Target::Extension {
                browser: BrowserKind::Firefox,
            },
        ] {
            let dec = verify_and_decide(
                &b,
                &s,
                &trust,
                &missing,
                Some(Version::new(0, 4, 0)),
                None,
                NOW,
            )
            .unwrap();
            assert!(
                matches!(dec, Decision::NoTarget { .. }),
                "target {missing:?}"
            );
        }
    }

    #[test]
    fn universal_dmg_matches_both_mac_arches() {
        let (sk, trust) = gen_keypair();
        let m = json!({
            "schema": 1,
            "product": "passgui",
            "version": "0.4.2",
            "commit": COMMIT,
            "expires": EXPIRES,
            "artifacts": [{
                "kind": "dmg",
                "os": "macos",
                "arch": "universal",
                "file": "passGUI-0.4.2-universal.dmg",
                "size": 10_000_000,
                "sha256": SHA
            }]
        });
        let b = serde_json::to_vec(&m).unwrap();
        let s = sign(&sk, &b);
        for arch in ["aarch64", "x86_64"] {
            let target = Target::App {
                package: Package::Dmg,
                os: "macos".into(),
                arch: arch.into(),
            };
            let dec = verify_and_decide(
                &b,
                &s,
                &trust,
                &target,
                Some(Version::new(0, 4, 1)),
                None,
                NOW,
            )
            .unwrap();
            assert!(matches!(
                dec,
                Decision::Available {
                    artifact: Some(_),
                    ..
                }
            ));
        }
    }

    #[test]
    fn version_and_replay_table_including_numeric_compare_and_bad_versions() {
        let (sk, trust) = gen_keypair();
        let target = linux_appimage();

        // Below floor -> refused as replay
        let b = serde_json::to_vec(&sample_manifest_json("0.4.1")).unwrap();
        let s = sign(&sk, &b);
        assert_eq!(
            verify_and_decide(
                &b,
                &s,
                &trust,
                &target,
                Some(Version::new(0, 4, 0)),
                Some(Version::new(0, 4, 2)),
                NOW
            ),
            Err(ManifestError::Replay {
                manifest: Version::new(0, 4, 1),
                floor: Version::new(0, 4, 2),
            })
        );

        // At floor, equal to installed -> UpToDate (renewed manifest passes)
        let b = serde_json::to_vec(&sample_manifest_json("0.4.2")).unwrap();
        let s = sign(&sk, &b);
        assert!(matches!(
            verify_and_decide(
                &b,
                &s,
                &trust,
                &target,
                Some(Version::new(0, 4, 2)),
                Some(Version::new(0, 4, 2)),
                NOW
            ),
            Ok(Decision::UpToDate { .. })
        ));

        // At floor, above installed -> Available
        assert!(matches!(
            verify_and_decide(
                &b,
                &s,
                &trust,
                &target,
                Some(Version::new(0, 4, 1)),
                Some(Version::new(0, 4, 2)),
                NOW
            ),
            Ok(Decision::Available { .. })
        ));

        // Numeric compare: 0.4.10 > 0.4.9
        let b = serde_json::to_vec(&sample_manifest_json("0.4.10")).unwrap();
        let s = sign(&sk, &b);
        assert!(matches!(
            verify_and_decide(
                &b,
                &s,
                &trust,
                &target,
                Some(Version::new(0, 4, 9)),
                Some(Version::new(0, 4, 9)),
                NOW
            ),
            Ok(Decision::Available { .. })
        ));

        // Extension with unknown installed version: replay check still applies, otherwise offered
        let ext_target = Target::Extension {
            browser: BrowserKind::Chromium,
        };
        assert!(matches!(
            verify_and_decide(
                &b,
                &s,
                &trust,
                &ext_target,
                None,
                Some(Version::new(0, 4, 10)),
                NOW
            ),
            Ok(Decision::Available {
                artifact: Some(_),
                ..
            })
        ));

        // Refused version formats
        for bad in ["0.5.0-rc.1", "v0.5.0", "00.4.1"] {
            let mut m = sample_manifest_json("0.5.0");
            m["version"] = json!(bad);
            let b = serde_json::to_vec(&m).unwrap();
            assert!(
                matches!(
                    verify_manifest(&b, &sign(&sk, &b), &trust, NOW),
                    Err(ManifestError::InvalidVersion(_))
                ),
                "version {bad} must be refused"
            );
        }
    }

    #[test]
    fn refuses_bad_filenames_duplicates_and_size_limits() {
        let (sk, trust) = gen_keypair();

        for bad_file in [
            "../passGUI-0.4.2-x86_64.AppImage",
            "sub/passGUI-0.4.2-x86_64.AppImage",
            "passGUI-0.4.3-x86_64.AppImage",
            "evil.AppImage",
        ] {
            let mut m = sample_manifest_json("0.4.2");
            m["artifacts"][0]["file"] = json!(bad_file);
            let b = serde_json::to_vec(&m).unwrap();
            assert!(
                matches!(
                    verify_manifest(&b, &sign(&sk, &b), &trust, NOW),
                    Err(ManifestError::InvalidArtifact(_))
                ),
                "file {bad_file} must be refused"
            );
        }

        // Duplicate target
        let mut m = sample_manifest_json("0.4.2");
        let first = m["artifacts"][0].clone();
        m["artifacts"].as_array_mut().unwrap().push(first);
        let b = serde_json::to_vec(&m).unwrap();
        assert!(matches!(
            verify_manifest(&b, &sign(&sk, &b), &trust, NOW),
            Err(ManifestError::DuplicateTarget(_))
        ));

        // Size 0
        let mut m = sample_manifest_json("0.4.2");
        m["artifacts"][0]["size"] = json!(0);
        let b = serde_json::to_vec(&m).unwrap();
        assert!(matches!(
            verify_manifest(&b, &sign(&sk, &b), &trust, NOW),
            Err(ManifestError::InvalidArtifact(_))
        ));

        // Size > 512 MiB
        let mut m = sample_manifest_json("0.4.2");
        m["artifacts"][0]["size"] = json!(MAX_ARTIFACT_BYTES + 1);
        let b = serde_json::to_vec(&m).unwrap();
        assert!(matches!(
            verify_manifest(&b, &sign(&sk, &b), &trust, NOW),
            Err(ManifestError::InvalidArtifact(_))
        ));
    }

    #[test]
    fn verify_release_dir_checks_signature_and_every_artifact_file() {
        let (sk, trust) = gen_keypair();
        let dir = tempfile::tempdir().unwrap();
        let payload = b"fake-appimage-artifact-bytes";
        let sha_hex = {
            let d = Sha256::digest(payload);
            let mut s = String::with_capacity(64);
            for b in d {
                use std::fmt::Write as _;
                let _ = write!(&mut s, "{b:02x}");
            }
            s
        };
        let art_file = "passGUI-0.4.2-x86_64.AppImage";
        fs::write(dir.path().join(art_file), payload).unwrap();

        let doc = json!({
            "schema": 1,
            "product": "passgui",
            "version": "0.4.2",
            "commit": COMMIT,
            "expires": EXPIRES,
            "artifacts": [{
                "kind": "appimage",
                "os": "linux",
                "arch": "x86_64",
                "file": art_file,
                "size": payload.len() as u64,
                "sha256": sha_hex
            }]
        });
        let manifest_bytes = serde_json::to_vec_pretty(&doc).unwrap();
        let sig_bytes = sign(&sk, &manifest_bytes);
        fs::write(dir.path().join("update.json"), &manifest_bytes).unwrap();
        fs::write(dir.path().join("update.json.sig"), &sig_bytes).unwrap();

        let verified = verify_release_dir(dir.path(), &trust, NOW).unwrap();
        assert_eq!(verified.version, Version::new(0, 4, 2));

        // Corrupt artifact byte -> refused
        let mut bad = payload.to_vec();
        bad[0] ^= 0x01;
        fs::write(dir.path().join(art_file), &bad).unwrap();
        assert!(verify_release_dir(dir.path(), &trust, NOW).is_err());
    }
}
