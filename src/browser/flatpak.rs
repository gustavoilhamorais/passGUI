//! Opt-in Native Messaging support for sandboxed Flatpak browsers on Linux.
//!
//! Design invariants:
//! - Never uses `flatpak-spawn --host`, `--talk-name=org.freedesktop.Flatpak`, or
//!   `org.freedesktop.NativeMessagingProxy`, and never edits Firefox `about:config`.
//! - Closed allowlist of 6 Flatpak browser app-ids, confirmed installed via `flatpak info`.
//! - Both Flatpak filesystem overrides are read-only (`:ro`):
//!   - `xdg-run/passgui:ro`
//!   - `xdg-data/passgui/native-host:ro`
//! - Uses a surgical INI editor on `~/.local/share/flatpak/overrides/<app-id>` for both install
//!   and uninstall (never `--reset` and never `--nofilesystem`).

use super::hosts::{self, HOST_NAME};
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Relay-only binary for sandboxed Flatpak browsers (no process spawning).
pub const RELAY_BINARY: &str = "passgui-native-relay";

/// Dedicated directory under `$HOME` exposed read-only to Flatpak browsers. Kept separate from
/// `~/.local/share/passgui/bin`, which stores `passgui-launcher` for AppImage.
pub const RELAY_SUBDIR: &str = ".local/share/passgui/native-host";

/// Read-only bind-mount of passGUI's runtime socket directory.
///
/// Empirically verified inside `com.google.Chrome` Flatpak: the Linux kernel ignores `MS_RDONLY`
/// on `S_IFSOCK` inodes during `connect(2)` (only checking socket mode 0600 + uid), while `chmod`,
/// `unlink`, and `bind` on the directory fail with `EROFS`. Do not "fix" this back to read-write.
pub const SOCKET_OVERRIDE_TOKEN: &str = "xdg-run/passgui:ro";

/// Legacy writable socket token: if already present in a user's override file, installing upgrades
/// it in-place to [`SOCKET_OVERRIDE_TOKEN`].
pub const SOCKET_OVERRIDE_WRITABLE_TOKEN: &str = "xdg-run/passgui";

/// Read-only bind-mount of the dedicated relay directory.
pub const RELAY_OVERRIDE_TOKEN: &str = "xdg-data/passgui/native-host:ro";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlatpakBrowser {
    pub app_id: &'static str,
    pub name: &'static str,
    pub profile_root: PathBuf,
    pub hosts_dir: PathBuf,
    pub firefox: bool,
}

impl FlatpakBrowser {
    pub fn manifest_path(&self) -> PathBuf {
        self.hosts_dir.join(format!("{HOST_NAME}.json"))
    }

    pub fn override_path(&self, home: &Path) -> PathBuf {
        override_file_path(home, self.app_id)
    }
}

/// What Settings → Browser integration and the per-browser confirmation dialog display.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlatpakStatus {
    pub app_id: &'static str,
    pub name: &'static str,
    pub firefox: bool,
    /// Manifest is present and either the proxy is active or both `:ro` override tokens are set.
    pub registered: bool,
    /// Manifest is present, but override is missing `:ro` tokens or still has the writable token.
    pub needs_upgrade: bool,
    /// Firefox Flatpak already has `xdg-native-messaging-proxy` enabled by the user/distro.
    pub uses_proxy: bool,
    pub override_path: PathBuf,
    pub override_diff: String,
    pub manifest_path: PathBuf,
}

/// Closed allowlist of supported Flatpak browsers.
pub fn known_flatpaks(home: &Path) -> Vec<FlatpakBrowser> {
    let var = home.join(".var/app");
    let chromium = |app_id, name, sub: &str| {
        let root = var.join(app_id).join(sub);
        FlatpakBrowser {
            app_id,
            name,
            hosts_dir: root.join("NativeMessagingHosts"),
            profile_root: root,
            firefox: false,
        }
    };
    vec![
        chromium("com.google.Chrome", "Google Chrome (Flatpak)", "config/google-chrome"),
        chromium("org.chromium.Chromium", "Chromium (Flatpak)", "config/chromium"),
        chromium(
            "com.brave.Browser",
            "Brave (Flatpak)",
            "config/BraveSoftware/Brave-Browser",
        ),
        chromium("com.microsoft.Edge", "Microsoft Edge (Flatpak)", "config/microsoft-edge"),
        chromium("com.vivaldi.Vivaldi", "Vivaldi (Flatpak)", "config/vivaldi"),
        FlatpakBrowser {
            app_id: "org.mozilla.firefox",
            name: "Firefox (Flatpak)",
            profile_root: var.join("org.mozilla.firefox/.mozilla/firefox"),
            hosts_dir: var.join("org.mozilla.firefox/.mozilla/native-messaging-hosts"),
            firefox: true,
        },
    ]
}

pub fn find_allowed(home: &Path, app_id: &str) -> Option<FlatpakBrowser> {
    known_flatpaks(home)
        .into_iter()
        .find(|b| b.app_id == app_id)
}

pub fn override_file_path(home: &Path, app_id: &str) -> PathBuf {
    home.join(".local/share/flatpak/overrides").join(app_id)
}

pub fn relay_dest_dir(home: &Path) -> PathBuf {
    home.join(RELAY_SUBDIR)
}

pub fn relay_dest_path(home: &Path) -> PathBuf {
    relay_dest_dir(home).join(RELAY_BINARY)
}

/// Finds `passgui-native-relay` installed next to the running `passgui` executable.
pub fn find_relay_source() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .map(|e| e.with_file_name(RELAY_BINARY))
        .filter(|p| p.is_file())
}

/// Confirms `app_id` is actually installed in Flatpak (a leftover `~/.var/app/` folder is not
/// enough to authorize an override).
#[cfg(target_os = "linux")]
pub fn is_flatpak_installed(app_id: &str) -> bool {
    Command::new("flatpak")
        .args(["info", app_id])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(not(target_os = "linux"))]
pub fn is_flatpak_installed(_app_id: &str) -> bool {
    false
}

/// Returns `true` when Firefox Flatpak already has `xdg-native-messaging-proxy` installed,
/// permitted in Flatpak, and enabled in at least one profile. passGUI never enables this proxy.
#[cfg(target_os = "linux")]
pub fn firefox_proxy_active(home: &Path) -> bool {
    let service = "org.freedesktop.NativeMessagingProxy.service";
    let service_exists = Path::new("/usr/share/dbus-1/services")
        .join(service)
        .is_file()
        || home.join(".local/share/dbus-1/services").join(service).is_file();
    if !service_exists {
        return false;
    }

    let has_talk_in = |text: &str| {
        let mut in_bus = false;
        for raw in text.lines() {
            let line = raw.trim();
            if line.starts_with('[') && line.ends_with(']') {
                in_bus = line == "[Session Bus Policy]";
                continue;
            }
            if in_bus && line == "org.freedesktop.NativeMessagingProxy=talk" {
                return true;
            }
        }
        false
    };

    let static_perms = Command::new("flatpak")
        .args(["info", "--show-permissions", "org.mozilla.firefox"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .unwrap_or_default();
    let user_override =
        fs::read_to_string(override_file_path(home, "org.mozilla.firefox")).unwrap_or_default();
    if !has_talk_in(&static_perms) && !has_talk_in(&user_override) {
        return false;
    }

    firefox_profile_enables_proxy(&home.join(".var/app/org.mozilla.firefox/.mozilla/firefox"))
}

#[cfg(not(target_os = "linux"))]
pub fn firefox_proxy_active(_home: &Path) -> bool {
    false
}

fn firefox_profile_enables_proxy(profiles_root: &Path) -> bool {
    let Ok(entries) = fs::read_dir(profiles_root) else {
        return false;
    };
    let pref = "widget.use-xdg-desktop-portal.native-messaging-proxy";
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        for name in ["user.js", "prefs.js"] {
            let Ok(content) = fs::read_to_string(dir.join(name)) else {
                continue;
            };
            for line in content.lines() {
                if !line.contains(pref) {
                    continue;
                }
                if let Some((_, rest)) = line.split_once(pref) {
                    let val: String = rest
                        .chars()
                        .skip_while(|c| !c.is_ascii_digit())
                        .take_while(|c| c.is_ascii_digit())
                        .collect();
                    if matches!(val.as_str(), "1" | "2") {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// Detects installed Flatpak browsers from the closed allowlist and builds their status.
#[cfg(target_os = "linux")]
pub fn detect_statuses(home: &Path) -> Vec<FlatpakStatus> {
    let mut out = Vec::new();
    for browser in known_flatpaks(home) {
        if !is_flatpak_installed(browser.app_id) {
            continue;
        }
        let uses_proxy = browser.firefox && firefox_proxy_active(home);
        let override_path = browser.override_path(home);
        let existing_override = fs::read_to_string(&override_path).ok();
        let manifest_path = if uses_proxy {
            home.join(".mozilla/native-messaging-hosts")
                .join(format!("{HOST_NAME}.json"))
        } else {
            browser.manifest_path()
        };
        let manifest_exists = manifest_path.is_file();
        let (registered, needs_upgrade) = if uses_proxy {
            (manifest_exists, false)
        } else {
            let has_tokens = existing_override
                .as_deref()
                .is_some_and(has_override_tokens);
            let has_writable = existing_override
                .as_deref()
                .is_some_and(has_writable_socket_token);
            let reg = manifest_exists && has_tokens && !has_writable;
            let upgrade = manifest_exists && (!has_tokens || has_writable);
            (reg, upgrade)
        };
        let override_diff = if uses_proxy {
            String::new()
        } else {
            override_diff(existing_override.as_deref())
        };
        out.push(FlatpakStatus {
            app_id: browser.app_id,
            name: browser.name,
            firefox: browser.firefox,
            registered,
            needs_upgrade,
            uses_proxy,
            override_path,
            override_diff,
            manifest_path,
        });
    }
    out
}

#[cfg(not(target_os = "linux"))]
pub fn detect_statuses(_home: &Path) -> Vec<FlatpakStatus> {
    Vec::new()
}

// ---------------------------------------------------------------------------
// Surgical INI editor for ~/.local/share/flatpak/overrides/<app-id>
// ---------------------------------------------------------------------------

fn parse_fs_tokens(val: &str) -> Vec<String> {
    val.split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

fn format_fs_tokens(tokens: &[String]) -> String {
    let mut s = tokens.join(";");
    s.push(';');
    s
}

/// Returns `true` if `[Context] filesystems=` contains both required `:ro` tokens and does not
/// contain the legacy writable `xdg-run/passgui` token.
pub fn has_override_tokens(existing: &str) -> bool {
    let Some(tokens) = read_context_filesystems(existing) else {
        return false;
    };
    tokens.iter().any(|t| t == SOCKET_OVERRIDE_TOKEN)
        && tokens.iter().any(|t| t == RELAY_OVERRIDE_TOKEN)
        && !tokens.iter().any(|t| t == SOCKET_OVERRIDE_WRITABLE_TOKEN)
}

/// Returns `true` if `[Context] filesystems=` contains the legacy writable `xdg-run/passgui`.
pub fn has_writable_socket_token(existing: &str) -> bool {
    read_context_filesystems(existing)
        .is_some_and(|tokens| tokens.iter().any(|t| t == SOCKET_OVERRIDE_WRITABLE_TOKEN))
}

fn read_context_filesystems(content: &str) -> Option<Vec<String>> {
    let mut in_context = false;
    for raw in content.lines() {
        let line = raw.trim();
        if line.starts_with('[') && line.ends_with(']') {
            in_context = line == "[Context]";
            continue;
        }
        if in_context
            && let Some((k, v)) = line.split_once('=')
            && k.trim() == "filesystems"
        {
            return Some(parse_fs_tokens(v));
        }
    }
    None
}

/// Adds `xdg-run/passgui:ro` and `xdg-data/passgui/native-host:ro` to `[Context] filesystems=`,
/// replacing any legacy writable `xdg-run/passgui` token in place while preserving all other
/// sections, keys, comments, and unrelated filesystem tokens.
pub fn apply_override_ini(existing: Option<&str>) -> String {
    let content = existing.unwrap_or("");
    let mut lines: Vec<String> = content.lines().map(str::to_owned).collect();

    let mut context_start: Option<usize> = None;
    let mut context_end: usize = lines.len();
    let mut fs_line_idx: Option<usize> = None;

    for (i, raw) in lines.iter().enumerate() {
        let trimmed = raw.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            if context_start.is_some() {
                context_end = i;
                break;
            }
            if trimmed == "[Context]" {
                context_start = Some(i);
            }
        } else if context_start.is_some()
            && let Some((k, _)) = trimmed.split_once('=')
            && k.trim() == "filesystems"
        {
            fs_line_idx = Some(i);
        }
    }

    let mut tokens = match fs_line_idx {
        Some(idx) => {
            let val = lines[idx].split_once('=').map_or("", |(_, v)| v);
            parse_fs_tokens(val)
        }
        None => Vec::new(),
    };

    // Replace legacy writable token in-place, deduplicating.
    let mut deduped: Vec<String> = Vec::with_capacity(tokens.len() + 2);
    for t in tokens.drain(..) {
        let normalized = if t == SOCKET_OVERRIDE_WRITABLE_TOKEN {
            SOCKET_OVERRIDE_TOKEN.to_owned()
        } else {
            t
        };
        if !deduped.contains(&normalized) {
            deduped.push(normalized);
        }
    }
    for req in [SOCKET_OVERRIDE_TOKEN, RELAY_OVERRIDE_TOKEN] {
        if !deduped.iter().any(|t| t == req) {
            deduped.push(req.to_owned());
        }
    }

    let new_fs_line = format!("filesystems={}", format_fs_tokens(&deduped));

    if let Some(idx) = fs_line_idx {
        lines[idx] = new_fs_line;
    } else if let Some(start) = context_start {
        // Insert before trailing blank lines of [Context].
        let mut insert_at = context_end;
        while insert_at > start + 1 && lines[insert_at - 1].trim().is_empty() {
            insert_at -= 1;
        }
        lines.insert(insert_at, new_fs_line);
    } else {
        if !lines.is_empty() && !lines.last().unwrap().trim().is_empty() {
            lines.push(String::new());
        }
        lines.push("[Context]".to_owned());
        lines.push(new_fs_line);
    }

    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// Surgically removes ONLY `xdg-run/passgui:ro` and `xdg-data/passgui/native-host:ro` from
/// `[Context] filesystems=`. Removes `filesystems=` if empty, removes `[Context]` if empty, and
/// returns `None` if no meaningful content remains (so the caller deletes the file).
pub fn remove_override_ini(existing: &str) -> Option<String> {
    let mut lines: Vec<String> = existing.lines().map(str::to_owned).collect();

    let mut context_start: Option<usize> = None;
    let mut context_end: usize = lines.len();
    let mut fs_line_idx: Option<usize> = None;

    for (i, raw) in lines.iter().enumerate() {
        let trimmed = raw.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            if context_start.is_some() {
                context_end = i;
                break;
            }
            if trimmed == "[Context]" {
                context_start = Some(i);
            }
        } else if context_start.is_some()
            && let Some((k, _)) = trimmed.split_once('=')
            && k.trim() == "filesystems"
        {
            fs_line_idx = Some(i);
        }
    }

    if let Some(idx) = fs_line_idx {
        let val = lines[idx].split_once('=').map_or("", |(_, v)| v);
        let remaining: Vec<String> = parse_fs_tokens(val)
            .into_iter()
            .filter(|t| t != SOCKET_OVERRIDE_TOKEN && t != RELAY_OVERRIDE_TOKEN)
            .collect();
        if remaining.is_empty() {
            lines.remove(idx);
            context_end -= 1;
        } else {
            lines[idx] = format!("filesystems={}", format_fs_tokens(&remaining));
        }
    }

    // If [Context] has no remaining key=value lines or comments, remove the section header.
    if let Some(start) = context_start {
        let has_body = lines[start + 1..context_end]
            .iter()
            .any(|l| !l.trim().is_empty());
        if !has_body {
            lines.drain(start..context_end);
        }
    }

    // Trim leading/trailing blank lines; if nothing remains, delete the file.
    while lines.first().is_some_and(|l| l.trim().is_empty()) {
        lines.remove(0);
    }
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    if lines.is_empty() {
        return None;
    }

    let mut out = lines.join("\n");
    out.push('\n');
    Some(out)
}

/// Human-readable diff preview of the exact `[Context]` override change shown before applying.
pub fn override_diff(existing: Option<&str>) -> String {
    let existing_str = existing.unwrap_or("");
    let had_context = existing_str.lines().any(|l| l.trim() == "[Context]");
    let existing_tokens = read_context_filesystems(existing_str).unwrap_or_default();

    let mut lines = Vec::new();
    if had_context {
        lines.push("  [Context]".to_owned());
    } else {
        lines.push("+ [Context]".to_owned());
    }
    if existing_tokens.iter().any(|t| t == SOCKET_OVERRIDE_WRITABLE_TOKEN) {
        lines.push(format!("- filesystems={SOCKET_OVERRIDE_WRITABLE_TOKEN}"));
    }
    let mut added = Vec::new();
    for req in [SOCKET_OVERRIDE_TOKEN, RELAY_OVERRIDE_TOKEN] {
        if !existing_tokens.iter().any(|t| t == req) {
            added.push(req);
        }
    }
    if added.is_empty() {
        lines.push(format!(
            "  filesystems={SOCKET_OVERRIDE_TOKEN};{RELAY_OVERRIDE_TOKEN};"
        ));
    } else {
        for tok in added {
            lines.push(format!("+ filesystems+={tok}"));
        }
    }
    lines.join("\n")
}

// ---------------------------------------------------------------------------
// Pure-Rust noexec mount check (/proc/self/mountinfo) + relay staging
// ---------------------------------------------------------------------------

fn unescape_mountinfo_path(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 3 < bytes.len() {
            let oct = &raw[i + 1..i + 4];
            if oct.bytes().all(|b| matches!(b, b'0'..=b'7'))
                && let Ok(val) = u8::from_str_radix(oct, 8)
            {
                out.push(val as char);
                i += 4;
                continue;
            }
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

/// Parses Linux `/proc/self/mountinfo` and returns `true` if the longest matching mount point for
/// `canonical_path` has the `noexec` option (in either per-mount or superblock options).
pub fn mountinfo_is_noexec(mountinfo: &str, canonical_path: &Path) -> bool {
    let mut best_len: usize = 0;
    let mut best_noexec = false;

    for line in mountinfo.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        if fields.len() < 7 {
            continue;
        }
        let mount_point_str = unescape_mountinfo_path(fields[4]);
        let mount_point = Path::new(&mount_point_str);
        if !canonical_path.starts_with(mount_point) {
            continue;
        }
        let len = mount_point_str.len();
        if len < best_len {
            continue;
        }
        let mount_opts = fields[5];
        let super_opts = fields
            .iter()
            .position(|&f| f == "-")
            .and_then(|sep| fields.get(sep + 3).copied())
            .unwrap_or("");
        let is_noexec = mount_opts.split(',').any(|o| o == "noexec")
            || super_opts.split(',').any(|o| o == "noexec");
        best_len = len;
        best_noexec = is_noexec;
    }

    best_noexec
}

fn check_dir_not_noexec(dir: &Path) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        if let Ok(canon) = fs::canonicalize(dir)
            && let Ok(info) = fs::read_to_string("/proc/self/mountinfo")
            && mountinfo_is_noexec(&info, &canon)
        {
            return Err(format!(
                "{} is mounted noexec; passGUI cannot run {} there.",
                dir.display(),
                RELAY_BINARY
            ));
        }
    }
    let _ = dir;
    Ok(())
}

fn own_uid(home: &Path) -> u32 {
    fs::metadata(home).map_or(0, |m| m.uid())
}

/// Copies `source` atomically into `~/.local/share/passgui/native-host/passgui-native-relay`,
/// enforces mode `0755`, checks that the mount is not `noexec`, verifies ownership/permissions,
/// and runs `--check` to ensure the binary executes cleanly. Never falls back to `~/.var/app/...`.
pub fn stage_relay(home: &Path, source: &Path) -> Result<PathBuf, String> {
    if !source.is_file() {
        return Err(format!(
            "{RELAY_BINARY} isn't installed at {}",
            source.display()
        ));
    }
    let dir = relay_dest_dir(home);
    fs::create_dir_all(&dir).map_err(|e| format!("creating {}: {e}", dir.display()))?;
    check_dir_not_noexec(&dir)?;

    let dest = relay_dest_path(home);
    let tmp = dir.join(format!("{RELAY_BINARY}.tmp"));
    fs::copy(source, &tmp).map_err(|e| format!("copying {RELAY_BINARY}: {e}"))?;
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755))
        .map_err(|e| format!("setting permissions on {RELAY_BINARY}: {e}"))?;
    fs::rename(&tmp, &dest).map_err(|e| format!("installing {RELAY_BINARY}: {e}"))?;

    let meta = fs::symlink_metadata(&dest)
        .map_err(|e| format!("checking {}: {e}", dest.display()))?;
    let uid = own_uid(home);
    if !meta.file_type().is_file() || (uid != 0 && meta.uid() != uid) {
        return Err(format!(
            "{} must be a regular file owned by you.",
            dest.display()
        ));
    }
    let mode = meta.mode() & 0o777;
    if mode != 0o755 || mode & 0o022 != 0 {
        return Err(format!(
            "{} has unexpected permissions {:04o} (expected 0755).",
            dest.display(),
            mode
        ));
    }

    let check = Command::new(&dest)
        .arg("--check")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("running {} --check: {e}", dest.display()))?;
    if !check.success() {
        return Err(format!(
            "{} failed its self-check (exit {}).",
            dest.display(),
            check
        ));
    }

    Ok(dest)
}

fn write_atomic(path: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("creating {}: {e}", parent.display()))?;
    }
    let tmp = path.with_extension("passgui-tmp");
    fs::write(&tmp, content).map_err(|e| format!("writing {}: {e}", path.display()))?;
    fs::rename(&tmp, path).map_err(|e| format!("installing {}: {e}", path.display()))
}

/// Installs Flatpak integration for a single allowlisted `app_id`.
pub fn install_flatpak(home: &Path, app_id: &str) -> Result<FlatpakBrowser, String> {
    let browser = find_allowed(home, app_id)
        .ok_or_else(|| format!("{app_id} is not a supported Flatpak browser."))?;
    if !is_flatpak_installed(app_id) {
        return Err(format!("{} ({app_id}) isn't installed in Flatpak.", browser.name));
    }
    if browser.firefox && firefox_proxy_active(home) {
        let host = hosts::host_binary(home)?;
        let hosts_dir = home.join(".mozilla/native-messaging-hosts");
        fs::create_dir_all(&hosts_dir)
            .and_then(|()| {
                fs::write(
                    hosts_dir.join(format!("{HOST_NAME}.json")),
                    hosts::manifest(&host, true),
                )
            })
            .map_err(|e| format!("{}: {e}", browser.name))?;
        return Ok(browser);
    }
    let relay_source = find_relay_source().ok_or_else(|| {
        format!("{RELAY_BINARY} isn't installed next to passGUI. Install passGUI from its package, or build it with cargo.")
    })?;
    install_flatpak_with(home, app_id, &relay_source, |_| true)
}

/// Core Flatpak installer with injectable `relay_source` and `check_installed` for testing.
///
/// Order: stage relay binary → write surgical override → write manifest.
/// If writing the manifest fails, the override is rolled back to its exact previous state.
pub fn install_flatpak_with(
    home: &Path,
    app_id: &str,
    relay_source: &Path,
    check_installed: impl Fn(&str) -> bool,
) -> Result<FlatpakBrowser, String> {
    let browser = find_allowed(home, app_id)
        .ok_or_else(|| format!("{app_id} is not a supported Flatpak browser."))?;
    if !check_installed(app_id) {
        return Err(format!("{} ({app_id}) isn't installed in Flatpak.", browser.name));
    }

    let relay = stage_relay(home, relay_source)?;

    let override_path = browser.override_path(home);
    let previous_override = fs::read_to_string(&override_path).ok();
    let updated_override = apply_override_ini(previous_override.as_deref());
    write_atomic(&override_path, &updated_override)?;

    let manifest_result = fs::create_dir_all(&browser.hosts_dir).and_then(|()| {
        fs::write(
            browser.manifest_path(),
            hosts::manifest(&relay, browser.firefox),
        )
    });

    if let Err(e) = manifest_result {
        // Roll back override to exact previous state.
        match previous_override {
            Some(prev) => {
                let _ = write_atomic(&override_path, &prev);
            }
            None => {
                let _ = fs::remove_file(&override_path);
            }
        }
        return Err(format!("{}: {e}", browser.name));
    }

    Ok(browser)
}

/// Surgically removes passGUI's manifest and only passGUI's two override tokens for `app_id`.
/// Leaves `~/.local/share/passgui/native-host/passgui-native-relay` intact (it belongs to passGUI).
pub fn uninstall_flatpak(home: &Path, app_id: &str) -> Result<FlatpakBrowser, String> {
    let browser = find_allowed(home, app_id)
        .ok_or_else(|| format!("{app_id} is not a supported Flatpak browser."))?;

    let manifest = browser.manifest_path();
    if manifest.is_file() {
        fs::remove_file(&manifest).map_err(|e| format!("{}: {e}", browser.name))?;
    }

    let override_path = browser.override_path(home);
    if let Ok(existing) = fs::read_to_string(&override_path) {
        match remove_override_ini(&existing) {
            Some(updated) => write_atomic(&override_path, &updated)?,
            None => {
                fs::remove_file(&override_path)
                    .map_err(|e| format!("removing {}: {e}", override_path.display()))?;
            }
        }
    }

    Ok(browser)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ini_apply_creates_and_is_idempotent() {
        let first = apply_override_ini(None);
        assert_eq!(
            first,
            "[Context]\nfilesystems=xdg-run/passgui:ro;xdg-data/passgui/native-host:ro;\n"
        );
        assert!(has_override_tokens(&first));
        assert!(!has_writable_socket_token(&first));
        assert_eq!(apply_override_ini(Some(&first)), first);
    }

    #[test]
    fn ini_apply_preserves_unrelated_settings_and_upgrades_writable_token() {
        let existing = "\
# user comment
[Context]
sockets=wayland;
filesystems=xdg-download;xdg-run/passgui;

[Environment]
MOZ_ENABLE_WAYLAND=1
";
        assert!(has_writable_socket_token(existing));
        let updated = apply_override_ini(Some(existing));
        assert!(updated.contains("# user comment"));
        assert!(updated.contains("sockets=wayland;"));
        assert!(updated.contains("MOZ_ENABLE_WAYLAND=1"));
        assert!(updated.contains(
            "filesystems=xdg-download;xdg-run/passgui:ro;xdg-data/passgui/native-host:ro;"
        ));
        assert!(!has_writable_socket_token(&updated));
        assert!(has_override_tokens(&updated));
    }

    #[test]
    fn ini_remove_is_surgical_and_deletes_when_empty() {
        let only_ours = apply_override_ini(None);
        assert_eq!(remove_override_ini(&only_ours), None);

        let mixed = "\
[Context]
sockets=wayland;
filesystems=xdg-download;xdg-run/passgui:ro;xdg-data/passgui/native-host:ro;

[Environment]
FOO=bar
";
        let after = remove_override_ini(mixed).unwrap();
        assert!(after.contains("sockets=wayland;"));
        assert!(after.contains("filesystems=xdg-download;"));
        assert!(after.contains("FOO=bar"));
        assert!(!after.contains("passgui"));
        assert!(!after.contains('!'));
    }

    #[test]
    fn ini_remove_drops_empty_context_section_but_keeps_other_sections() {
        let mixed = "\
[Context]
filesystems=xdg-run/passgui:ro;xdg-data/passgui/native-host:ro;

[Environment]
FOO=bar
";
        let after = remove_override_ini(mixed).unwrap();
        assert!(!after.contains("[Context]"));
        assert!(after.contains("[Environment]\nFOO=bar\n"));
    }

    #[test]
    fn mountinfo_detects_noexec_in_mount_and_super_options_and_longest_prefix() {
        let sample = "\
22 1 8:1 / / rw,relatime - ext4 /dev/sda1 rw
55 22 0:40 / /home/gus/.local/share rw,noexec,relatime - tmpfs tmpfs rw
56 22 0:41 / /home/gus/my\\040dir rw,relatime - ext4 /dev/sda2 rw,noexec
";
        assert!(!mountinfo_is_noexec(sample, Path::new("/home/gus/other")));
        assert!(mountinfo_is_noexec(
            sample,
            Path::new("/home/gus/.local/share/passgui/native-host")
        ));
        assert!(mountinfo_is_noexec(
            sample,
            Path::new("/home/gus/my dir/sub")
        ));
    }

    #[test]
    fn rejects_unknown_app_id_even_if_var_app_dir_exists() {
        let home = tempfile::tempdir().unwrap();
        fs::create_dir_all(home.path().join(".var/app/evil.App/config")).unwrap();
        let fake_relay = home.path().join("relay");
        fs::write(&fake_relay, "#!/bin/sh\nexit 0\n").unwrap();

        let err = install_flatpak_with(home.path(), "evil.App", &fake_relay, |_| true).unwrap_err();
        assert!(err.contains("not a supported Flatpak browser"));
    }

    #[test]
    fn install_uninstall_and_rollback_on_manifest_failure() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();

        let fake_relay = h.join("src-relay");
        fs::write(&fake_relay, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&fake_relay, fs::Permissions::from_mode(0o755)).unwrap();

        // Pre-existing user override that must be preserved.
        let ov_path = override_file_path(h, "com.google.Chrome");
        fs::create_dir_all(ov_path.parent().unwrap()).unwrap();
        fs::write(&ov_path, "[Context]\nsockets=wayland;\n").unwrap();

        let browser =
            install_flatpak_with(h, "com.google.Chrome", &fake_relay, |_| true).unwrap();
        assert!(browser.manifest_path().is_file());
        assert!(relay_dest_path(h).is_file());
        let ov = fs::read_to_string(&ov_path).unwrap();
        assert!(ov.contains("sockets=wayland;"));
        assert!(has_override_tokens(&ov));

        // Uninstall removes manifest and our tokens, keeps sockets=wayland; and keeps relay binary.
        uninstall_flatpak(h, "com.google.Chrome").unwrap();
        assert!(!browser.manifest_path().is_file());
        assert!(relay_dest_path(h).is_file());
        let ov_after = fs::read_to_string(&ov_path).unwrap();
        assert!(ov_after.contains("sockets=wayland;"));
        assert!(!ov_after.contains("passgui"));

        // Rollback test: make hosts_dir a regular file so manifest creation fails.
        let brave = find_allowed(h, "com.brave.Browser").unwrap();
        fs::create_dir_all(brave.hosts_dir.parent().unwrap()).unwrap();
        fs::write(&brave.hosts_dir, "blocker").unwrap();
        let err =
            install_flatpak_with(h, "com.brave.Browser", &fake_relay, |_| true).unwrap_err();
        assert!(err.contains("Brave (Flatpak)"));
        assert!(
            !override_file_path(h, "com.brave.Browser").exists(),
            "override must be rolled back when manifest write fails"
        );
    }
}
