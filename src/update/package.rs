//! Compile-time package identity (`PASSGUI_PACKAGE`, `PASSGUI_COMMIT`), `--build-info`, and
//! AppImage ownership checks.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// Magic bytes of a Type 2 AppImage at offset 8 (`AI\x02`).
pub const APPIMAGE_MAGIC: &[u8; 3] = b"AI\x02";
pub const APPIMAGE_MAGIC_OFFSET: u64 = 8;

/// Present in the compiled binary only when built with `--features update-test`.
#[cfg(feature = "update-test")]
pub const TEST_MARKER: &str = "passgui-update-test-build";

/// How this `passgui` binary was packaged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Package {
    Source,
    AppImage,
    Deb,
    Dmg,
}

const fn bytes_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// Parses `PASSGUI_PACKAGE` at compile time. An unknown value fails compilation.
pub const fn parse_package(raw: Option<&str>) -> Package {
    match raw {
        None => Package::Source,
        Some(s) if s.is_empty() || bytes_eq(s.as_bytes(), b"source") => Package::Source,
        Some(s) if bytes_eq(s.as_bytes(), b"appimage") => Package::AppImage,
        Some(s) if bytes_eq(s.as_bytes(), b"deb") => Package::Deb,
        Some(s) if bytes_eq(s.as_bytes(), b"dmg") => Package::Dmg,
        Some(_) => panic!("unknown PASSGUI_PACKAGE (expected appimage, deb, dmg, or unset)"),
    }
}

const fn non_empty_opt(raw: Option<&'static str>) -> Option<&'static str> {
    match raw {
        Some(s) if !s.is_empty() => Some(s),
        _ => None,
    }
}

pub const CURRENT_PACKAGE: Package = parse_package(option_env!("PASSGUI_PACKAGE"));
pub const CURRENT_COMMIT: Option<&'static str> = non_empty_opt(option_env!("PASSGUI_COMMIT"));

impl Package {
    pub const fn current() -> Self {
        CURRENT_PACKAGE
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Source => "source",
            Self::AppImage => "appimage",
            Self::Deb => "deb",
            Self::Dmg => "dmg",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Source => "Source build",
            Self::AppImage => "AppImage",
            Self::Deb => "Debian package (.deb)",
            Self::Dmg => "macOS app (.dmg)",
        }
    }

    pub const fn is_source(self) -> bool {
        matches!(self, Self::Source)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildInfo {
    pub version: String,
    pub commit: Option<String>,
    pub package: String,
    pub arch: String,
    pub update_key: Option<String>,
    pub test_updater: bool,
}

/// First 8 bytes of the SHA-256 of an Ed25519 public key, lowercase hex (16 chars).
pub fn key_fingerprint(pubkey: &[u8; 32]) -> String {
    let digest = Sha256::digest(pubkey);
    let mut out = String::with_capacity(16);
    for b in &digest[..8] {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

#[cfg(not(feature = "update-test"))]
fn active_key_fingerprint() -> Option<String> {
    // Wired to `trust::Trust::active()` in Task 4.
    None
}

#[cfg(feature = "update-test")]
fn active_key_fingerprint() -> Option<String> {
    let hex = option_env!("PASSGUI_UPDATE_TEST_PUBKEY")?;
    let bytes = decode_hex_32(hex)?;
    Some(key_fingerprint(&bytes))
}

#[cfg(feature = "update-test")]
fn decode_hex_32(hex: &str) -> Option<[u8; 32]> {
    let hex = hex.trim();
    if hex.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

pub fn build_info() -> BuildInfo {
    BuildInfo {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        commit: CURRENT_COMMIT.map(str::to_owned),
        package: Package::current().as_str().to_owned(),
        arch: std::env::consts::ARCH.to_owned(),
        update_key: active_key_fingerprint(),
        test_updater: cfg!(feature = "update-test"),
    }
}

/// Returns the running process's UID without `unsafe`.
#[cfg(unix)]
pub fn current_uid() -> io::Result<u32> {
    use std::os::unix::fs::MetadataExt;
    #[cfg(target_os = "linux")]
    if let Ok(meta) = fs::metadata("/proc/self") {
        return Ok(meta.uid());
    }
    passgui_ipc::own_uid()
}

/// Returns true iff `path` has at least 11 bytes and `AI\x02` at offset 8.
pub fn has_appimage_magic(path: &Path) -> io::Result<bool> {
    let mut f = fs::File::open(path)?;
    f.seek(SeekFrom::Start(APPIMAGE_MAGIC_OFFSET))?;
    let mut buf = [0u8; 3];
    match f.read_exact(&mut buf) {
        Ok(()) => Ok(&buf == APPIMAGE_MAGIC),
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(false),
        Err(e) => Err(e),
    }
}

/// Checks whether `(package, exe, appdir, appimage)` proves this process is running from its own
/// AppImage at `appimage`, rather than an inherited `$APPIMAGE` variable, symlink, relative path,
/// foreign file, or non-AppImage file.
pub fn check_own_appimage(
    package: Package,
    exe: &Path,
    appdir: Option<&Path>,
    appimage: Option<&Path>,
    expected_uid: Option<u32>,
) -> Result<PathBuf, String> {
    if package != Package::AppImage {
        return Err("not an AppImage build".into());
    }
    let appdir = appdir
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| "$APPDIR is not set".to_owned())?;
    let appimage = appimage
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| "$APPIMAGE is not set".to_owned())?;
    if !appimage.is_absolute() {
        return Err(format!(
            "$APPIMAGE must be absolute: {}",
            appimage.display()
        ));
    }

    let canon_appdir =
        fs::canonicalize(appdir).map_err(|e| format!("cannot resolve $APPDIR: {e}"))?;
    let canon_exe = fs::canonicalize(exe).map_err(|e| format!("cannot resolve executable: {e}"))?;
    if !canon_exe.starts_with(&canon_appdir) {
        return Err("executable is not inside $APPDIR (inherited $APPIMAGE)".into());
    }

    let meta = fs::symlink_metadata(appimage)
        .map_err(|e| format!("cannot inspect {}: {e}", appimage.display()))?;
    if meta.file_type().is_symlink() {
        return Err(format!(
            "$APPIMAGE must not be a symlink: {}",
            appimage.display()
        ));
    }
    if !meta.file_type().is_file() {
        return Err(format!(
            "$APPIMAGE must be a regular file: {}",
            appimage.display()
        ));
    }
    #[cfg(unix)]
    if let Some(uid) = expected_uid {
        use std::os::unix::fs::MetadataExt;
        if meta.uid() != uid {
            return Err(format!(
                "$APPIMAGE is not owned by you: {}",
                appimage.display()
            ));
        }
    }

    match has_appimage_magic(appimage) {
        Ok(true) => Ok(appimage.to_path_buf()),
        Ok(false) => Err(format!(
            "{} is not a Type 2 AppImage (missing magic)",
            appimage.display()
        )),
        Err(e) => Err(format!("cannot read {}: {e}", appimage.display())),
    }
}

/// Returns the verified path of this process's own AppImage, or an explanation of why it isn't
/// running from a replaceable AppImage.
pub fn own_appimage_checked() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| format!("cannot locate executable: {e}"))?;
    let appdir = std::env::var_os("APPDIR").map(PathBuf::from);
    let appimage = std::env::var_os("APPIMAGE").map(PathBuf::from);
    #[cfg(unix)]
    let uid = Some(current_uid().map_err(|e| format!("cannot determine current uid: {e}"))?);
    #[cfg(not(unix))]
    let uid = None;
    check_own_appimage(
        Package::current(),
        &exe,
        appdir.as_deref(),
        appimage.as_deref(),
        uid,
    )
}

/// Returns `Some(path)` only when this process is an AppImage build running inside its own
/// `$APPDIR` and `$APPIMAGE` points to a user-owned regular Type 2 AppImage file.
pub fn own_appimage() -> Option<PathBuf> {
    own_appimage_checked().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_appimage_bytes() -> Vec<u8> {
        let mut b = vec![0x7f, b'E', b'L', b'F', 2, 1, 1, 0];
        b.extend_from_slice(APPIMAGE_MAGIC);
        b.extend_from_slice(&[0u8; 32]);
        b
    }

    #[test]
    fn parses_known_package_names() {
        assert_eq!(parse_package(None), Package::Source);
        assert_eq!(parse_package(Some("")), Package::Source);
        assert_eq!(parse_package(Some("source")), Package::Source);
        assert_eq!(parse_package(Some("appimage")), Package::AppImage);
        assert_eq!(parse_package(Some("deb")), Package::Deb);
        assert_eq!(parse_package(Some("dmg")), Package::Dmg);

        assert_eq!(Package::Source.as_str(), "source");
        assert_eq!(Package::AppImage.as_str(), "appimage");
        assert_eq!(Package::Deb.as_str(), "deb");
        assert_eq!(Package::Dmg.as_str(), "dmg");
    }

    #[test]
    #[should_panic(expected = "unknown PASSGUI_PACKAGE")]
    fn unknown_package_name_panics() {
        let _ = parse_package(Some("flatpak"));
    }

    #[test]
    fn own_appimage_accepts_valid_image_and_refuses_bad_ones() {
        let dir = tempfile::tempdir().unwrap();
        let appdir = dir.path().join("appdir");
        let bin_dir = appdir.join("usr/bin");
        fs::create_dir_all(&bin_dir).unwrap();
        let exe = bin_dir.join("passgui");
        fs::write(&exe, b"bin").unwrap();

        let outside_exe = dir.path().join("other-passgui");
        fs::write(&outside_exe, b"bin").unwrap();

        let img = dir.path().join("passGUI.AppImage");
        fs::write(&img, fake_appimage_bytes()).unwrap();

        #[cfg(unix)]
        let uid = Some(current_uid().unwrap());
        #[cfg(not(unix))]
        let uid = None;

        // Valid case
        let ok = check_own_appimage(Package::AppImage, &exe, Some(&appdir), Some(&img), uid);
        assert_eq!(ok.unwrap(), img);

        // Non-AppImage build rejects even with valid env vars
        assert!(check_own_appimage(Package::Source, &exe, Some(&appdir), Some(&img), uid).is_err());

        // Inherited $APPIMAGE (exe outside $APPDIR)
        assert!(
            check_own_appimage(
                Package::AppImage,
                &outside_exe,
                Some(&appdir),
                Some(&img),
                uid
            )
            .is_err()
        );

        // Relative path
        assert!(
            check_own_appimage(
                Package::AppImage,
                &exe,
                Some(&appdir),
                Some(Path::new("passGUI.AppImage")),
                uid
            )
            .is_err()
        );

        // Symlink
        #[cfg(unix)]
        {
            let link = dir.path().join("link.AppImage");
            std::os::unix::fs::symlink(&img, &link).unwrap();
            assert!(
                check_own_appimage(Package::AppImage, &exe, Some(&appdir), Some(&link), uid)
                    .is_err()
            );
        }

        // Wrong magic
        let no_magic = dir.path().join("plain.AppImage");
        fs::write(&no_magic, b"\x7fELF\x02\x01\x01\x00NOPE0000").unwrap();
        assert!(
            check_own_appimage(Package::AppImage, &exe, Some(&appdir), Some(&no_magic), uid)
                .is_err()
        );

        // Too short for magic
        let short = dir.path().join("short.AppImage");
        fs::write(&short, b"short").unwrap();
        assert!(
            check_own_appimage(Package::AppImage, &exe, Some(&appdir), Some(&short), uid).is_err()
        );

        // Wrong owner
        #[cfg(unix)]
        assert!(
            check_own_appimage(
                Package::AppImage,
                &exe,
                Some(&appdir),
                Some(&img),
                uid.map(|u| u.wrapping_add(1)),
            )
            .is_err()
        );
    }
}
