//! Opt-in Native Messaging support for sandboxed Flatpak browsers on Linux.
//!
//! Design invariants:
//! - Never uses `flatpak-spawn --host`, `--talk-name=org.freedesktop.Flatpak`, or
//!   `org.freedesktop.NativeMessagingProxy`, and never edits Firefox `about:config`.
//! - Closed allowlist of 6 Flatpak browser app-ids, confirmed installed via `flatpak`.
//! - Both Flatpak filesystem overrides are read-only (`:ro`):
//!   - `xdg-run/passgui:ro`
//!   - `xdg-data/passgui/native-host:ro`
//! - Uses a surgical INI editor on `$FLATPAK_USER_DIR/overrides/<app-id>` (default
//!   `$XDG_DATA_HOME/flatpak/overrides/<app-id>`) for both install and uninstall (never `--reset`
//!   and never `--nofilesystem`).

use super::hosts::{self, HOST_NAME};
use std::collections::HashSet;
use std::fs;
use std::io;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Relay-only binary for sandboxed Flatpak browsers (no process spawning).
pub const RELAY_BINARY: &str = "passgui-native-relay";

/// Read-only bind-mount of passGUI's runtime socket directory.
///
/// Empirically verified inside `com.google.Chrome` Flatpak: the Linux kernel ignores `MS_RDONLY`
/// on `S_IFSOCK` inodes during `connect(2)` (only checking socket mode 0600 + uid), while `chmod`,
/// `unlink`, and `bind` on the directory fail with `EROFS`. Do not "fix" this back to read-write.
pub const SOCKET_OVERRIDE_TOKEN: &str = "xdg-run/passgui:ro";

/// Read-only bind-mount of the dedicated relay directory (`$XDG_DATA_HOME/passgui/native-host`).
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

    /// The manifest path actually used for this browser: native Firefox's host manifest when
    /// `uses_proxy` is true, else the Flatpak profile's `NativeMessagingHosts` manifest.
    pub fn effective_manifest_path(&self, home: &Path, uses_proxy: bool) -> PathBuf {
        if uses_proxy && self.firefox {
            firefox_host_manifest_path(home)
        } else {
            self.manifest_path()
        }
    }

    pub fn override_path(&self, home: &Path) -> PathBuf {
        override_file_path(home, self.app_id)
    }
}

/// Integration state of one installed Flatpak browser.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlatpakState {
    NotEnabled,
    Enabled,
    /// Manifest exists, but one or both `:ro` override tokens are missing.
    NeedsUpdate,
    /// Firefox Flatpak with `xdg-native-messaging-proxy` already enabled by the user/distro.
    Proxy { registered: bool },
}

/// What Settings → Browser integration and the per-browser confirmation dialog display.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlatpakStatus {
    pub app_id: &'static str,
    pub name: &'static str,
    pub state: FlatpakState,
    pub override_path: PathBuf,
    pub override_diff: String,
    /// Exact override content read when building the dialog preview, verified before applying.
    pub existing_override: Option<String>,
    pub manifest_path: PathBuf,
}

/// Snapshot of what the confirmation dialog showed the user, verified before writing to disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallExpectation {
    pub uses_proxy: bool,
    pub existing_override: Option<String>,
}

/// What [`install_flatpak`] applied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallOutcome {
    pub browser: FlatpakBrowser,
    pub used_proxy: bool,
}

/// Pure state derivation from `(manifest_exists, override_content, uses_proxy)`.
pub fn derive_state(
    manifest_exists: bool,
    override_content: Option<&str>,
    uses_proxy: bool,
) -> FlatpakState {
    if uses_proxy {
        return FlatpakState::Proxy {
            registered: manifest_exists,
        };
    }
    if !manifest_exists {
        return FlatpakState::NotEnabled;
    }
    if override_content.is_some_and(has_override_tokens) {
        FlatpakState::Enabled
    } else {
        FlatpakState::NeedsUpdate
    }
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

/// Resolves `$XDG_DATA_HOME` when non-empty and absolute, else `home/.local/share` — matching
/// Flatpak's `g_get_user_data_dir()` for `xdg-data/...`.
pub fn data_home(home: &Path) -> PathBuf {
    env_abs_path("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local/share"))
}

/// Resolves `$FLATPAK_USER_DIR` when non-empty and absolute, else `data_home(home)/flatpak`.
pub fn flatpak_user_dir(home: &Path) -> PathBuf {
    env_abs_path("FLATPAK_USER_DIR").unwrap_or_else(|| data_home(home).join("flatpak"))
}

fn env_abs_path(var: &str) -> Option<PathBuf> {
    std::env::var_os(var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

pub fn override_file_path(home: &Path, app_id: &str) -> PathBuf {
    flatpak_user_dir(home).join("overrides").join(app_id)
}

pub fn relay_dest_dir(home: &Path) -> PathBuf {
    data_home(home).join("passgui/native-host")
}

pub fn relay_dest_path(home: &Path) -> PathBuf {
    relay_dest_dir(home).join(RELAY_BINARY)
}

/// Native Firefox host manifest path, resolved from [`hosts::known_browsers`].
fn firefox_host_manifest_path(home: &Path) -> PathBuf {
    hosts::known_browsers(home)
        .into_iter()
        .find(|b| b.firefox)
        .map(|b| b.manifest_path())
        .unwrap_or_else(|| {
            home.join(".mozilla/native-messaging-hosts")
                .join(format!("{HOST_NAME}.json"))
        })
}

/// Finds `passgui-native-relay` installed next to the running `passgui` executable.
pub fn find_relay_source() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .map(|e| e.with_file_name(RELAY_BINARY))
        .filter(|p| p.is_file())
}

/// Confirms `app_id` is installed in Flatpak (a leftover `~/.var/app/` folder is not enough to
/// authorize an override).
pub fn is_flatpak_installed(app_id: &str) -> bool {
    if !cfg!(target_os = "linux") {
        return false;
    }
    Command::new("flatpak")
        .args(["info", app_id])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Lists all installed Flatpak application IDs in a single `flatpak list` invocation.
fn installed_flatpak_ids() -> HashSet<String> {
    if !cfg!(target_os = "linux") {
        return HashSet::new();
    }
    let Ok(out) = Command::new("flatpak")
        .args(["list", "--app", "--columns=application"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    else {
        return HashSet::new();
    };
    if !out.status.success() {
        return HashSet::new();
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| l.trim().to_owned())
        .filter(|l| !l.is_empty())
        .collect()
}

/// Returns `true` when Firefox Flatpak already has `xdg-native-messaging-proxy` installed,
/// permitted in Flatpak, and enabled in at least one profile. passGUI never enables this proxy.
pub fn firefox_proxy_active(home: &Path) -> bool {
    if !cfg!(target_os = "linux") {
        return false;
    }
    let service = "org.freedesktop.NativeMessagingProxy.service";
    let service_exists = Path::new("/usr/share/dbus-1/services")
        .join(service)
        .is_file()
        || data_home(home)
            .join("dbus-1/services")
            .join(service)
            .is_file();
    if !service_exists {
        return false;
    }

    let has_talk_in = |text: &str| {
        let lines: Vec<String> = text.lines().map(str::to_owned).collect();
        find_key(&lines, "[Session Bus Policy]", "org.freedesktop.NativeMessagingProxy")
            .and_then(|span| span.key_line)
            .and_then(|idx| lines[idx].split_once('='))
            .is_some_and(|(_, v)| v.trim() == "talk")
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

/// Detects installed Flatpak browsers from the closed allowlist using a single `flatpak list` call.
pub fn detect_statuses(home: &Path) -> Vec<FlatpakStatus> {
    if !cfg!(target_os = "linux") {
        return Vec::new();
    }
    let installed = installed_flatpak_ids();
    if installed.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for browser in known_flatpaks(home) {
        if !installed.contains(browser.app_id) {
            continue;
        }
        let uses_proxy = browser.firefox && firefox_proxy_active(home);
        let override_path = browser.override_path(home);
        let existing_override = fs::read_to_string(&override_path).ok();
        let manifest_path = browser.effective_manifest_path(home, uses_proxy);
        let state = derive_state(
            manifest_path.is_file(),
            existing_override.as_deref(),
            uses_proxy,
        );
        let override_diff = if uses_proxy {
            String::new()
        } else {
            override_diff(existing_override.as_deref())
        };
        out.push(FlatpakStatus {
            app_id: browser.app_id,
            name: browser.name,
            state,
            override_path,
            override_diff,
            existing_override,
            manifest_path,
        });
    }
    out
}

// ---------------------------------------------------------------------------
// Single surgical INI scanner & editor for Flatpak overrides
// ---------------------------------------------------------------------------

struct KeySpan {
    section_start: usize,
    section_end: usize,
    /// Index of the last matching `key=` line inside `section` (matching GKeyFile semantics).
    key_line: Option<usize>,
}

fn find_key(lines: &[String], section: &str, key: &str) -> Option<KeySpan> {
    let mut section_start: Option<usize> = None;
    let mut section_end: usize = lines.len();
    let mut key_line: Option<usize> = None;

    for (i, raw) in lines.iter().enumerate() {
        let trimmed = raw.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            if section_start.is_some() {
                section_end = i;
                break;
            }
            if trimmed == section {
                section_start = Some(i);
            }
        } else if section_start.is_some()
            && let Some((k, _)) = trimmed.split_once('=')
            && k.trim() == key
        {
            key_line = Some(i);
        }
    }

    section_start.map(|start| KeySpan {
        section_start: start,
        section_end,
        key_line,
    })
}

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

fn read_context_filesystems(content: &str) -> Option<Vec<String>> {
    let lines: Vec<String> = content.lines().map(str::to_owned).collect();
    let idx = find_key(&lines, "[Context]", "filesystems")?.key_line?;
    let val = lines[idx].split_once('=').map_or("", |(_, v)| v);
    Some(parse_fs_tokens(val))
}

/// Returns `true` if `[Context] filesystems=` contains both required `:ro` tokens.
pub fn has_override_tokens(existing: &str) -> bool {
    let Some(tokens) = read_context_filesystems(existing) else {
        return false;
    };
    tokens.iter().any(|t| t == SOCKET_OVERRIDE_TOKEN)
        && tokens.iter().any(|t| t == RELAY_OVERRIDE_TOKEN)
}

/// Appends `xdg-run/passgui:ro` and `xdg-data/passgui/native-host:ro` to `[Context] filesystems=`
/// if not already present, preserving all other sections, keys, comments, and user tokens intact.
pub fn apply_override_ini(existing: Option<&str>) -> String {
    let content = existing.unwrap_or("");
    let mut lines: Vec<String> = content.lines().map(str::to_owned).collect();
    let span = find_key(&lines, "[Context]", "filesystems");

    let mut tokens = match span.as_ref().and_then(|s| s.key_line) {
        Some(idx) => {
            let val = lines[idx].split_once('=').map_or("", |(_, v)| v);
            parse_fs_tokens(val)
        }
        None => Vec::new(),
    };

    for req in [SOCKET_OVERRIDE_TOKEN, RELAY_OVERRIDE_TOKEN] {
        if !tokens.iter().any(|t| t == req) {
            tokens.push(req.to_owned());
        }
    }

    let new_fs_line = format!("filesystems={}", format_fs_tokens(&tokens));

    match span {
        Some(KeySpan {
            key_line: Some(idx),
            ..
        }) => {
            lines[idx] = new_fs_line;
        }
        Some(KeySpan {
            section_start,
            section_end,
            key_line: None,
        }) => {
            let mut insert_at = section_end;
            while insert_at > section_start + 1 && lines[insert_at - 1].trim().is_empty() {
                insert_at -= 1;
            }
            lines.insert(insert_at, new_fs_line);
        }
        None => {
            if !lines.is_empty() && !lines.last().unwrap().trim().is_empty() {
                lines.push(String::new());
            }
            lines.push("[Context]".to_owned());
            lines.push(new_fs_line);
        }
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
    let mut span = find_key(&lines, "[Context]", "filesystems");

    if let Some(ref mut s) = span
        && let Some(idx) = s.key_line
    {
        let val = lines[idx].split_once('=').map_or("", |(_, v)| v);
        let remaining: Vec<String> = parse_fs_tokens(val)
            .into_iter()
            .filter(|t| t != SOCKET_OVERRIDE_TOKEN && t != RELAY_OVERRIDE_TOKEN)
            .collect();
        if remaining.is_empty() {
            lines.remove(idx);
            s.section_end -= 1;
        } else {
            lines[idx] = format!("filesystems={}", format_fs_tokens(&remaining));
        }
    }

    if let Some(s) = span {
        let has_body = lines[s.section_start + 1..s.section_end]
            .iter()
            .any(|l| !l.trim().is_empty());
        if !has_body {
            lines.drain(s.section_start..s.section_end);
        }
    }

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

/// Exact line diff between `existing` and `apply_override_ini(existing)`, derived directly from
/// the real output that will be written to disk.
pub fn override_diff(existing: Option<&str>) -> String {
    let before = existing.unwrap_or("");
    let after = apply_override_ini(existing);
    let old_lines: Vec<&str> = before.lines().collect();
    let new_lines: Vec<&str> = after.lines().collect();

    // Common prefix and suffix isolate the exact changed hunk (at most 1-3 lines).
    let mut prefix = 0;
    while prefix < old_lines.len()
        && prefix < new_lines.len()
        && old_lines[prefix] == new_lines[prefix]
    {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < old_lines.len() - prefix
        && suffix < new_lines.len() - prefix
        && old_lines[old_lines.len() - 1 - suffix] == new_lines[new_lines.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let mut out = Vec::new();
    if prefix > 0 {
        out.push(format!("  {}", old_lines[prefix - 1]));
    }
    for line in &old_lines[prefix..old_lines.len() - suffix] {
        out.push(format!("- {line}"));
    }
    for line in &new_lines[prefix..new_lines.len() - suffix] {
        out.push(format!("+ {line}"));
    }
    if out.is_empty() {
        for line in &new_lines {
            out.push(format!("  {line}"));
        }
    }
    out.join("\n")
}

// ---------------------------------------------------------------------------
// Relay staging, atomic writes, install & uninstall
// ---------------------------------------------------------------------------

fn temp_sibling(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy())
        .unwrap_or_else(|| "file".into());
    path.with_file_name(format!(".{name}.passgui-{}.tmp", std::process::id()))
}

fn write_atomic(path: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("creating {}: {e}", parent.display()))?;
    }
    let tmp = temp_sibling(path);
    if let Err(e) = fs::write(&tmp, content) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("writing {}: {e}", path.display()));
    }
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("installing {}: {e}", path.display()));
    }
    Ok(())
}

/// Copies `source` atomically into `$XDG_DATA_HOME/passgui/native-host/passgui-native-relay`,
/// enforces mode `0755`, verifies regular file + user ownership, and runs `--check` (catching
/// `noexec` mounts via `PermissionDenied`). Never falls back to `~/.var/app/...`.
pub fn stage_relay(home: &Path, source: &Path) -> Result<PathBuf, String> {
    if !source.is_file() {
        return Err(format!(
            "{RELAY_BINARY} isn't installed at {}",
            source.display()
        ));
    }
    let dir = relay_dest_dir(home);
    fs::create_dir_all(&dir).map_err(|e| format!("creating {}: {e}", dir.display()))?;

    let dest = relay_dest_path(home);
    let tmp = temp_sibling(&dest);
    if let Err(e) = fs::copy(source, &tmp) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("copying {RELAY_BINARY}: {e}"));
    }
    if let Err(e) = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755)) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("setting permissions on {RELAY_BINARY}: {e}"));
    }
    if let Err(e) = fs::rename(&tmp, &dest) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("installing {RELAY_BINARY}: {e}"));
    }

    let uid = passgui_ipc::own_uid_for(home)
        .map_err(|e| format!("reading uid of {}: {e}", home.display()))?;
    let meta = fs::symlink_metadata(&dest)
        .map_err(|e| format!("checking {}: {e}", dest.display()))?;
    if !meta.file_type().is_file() || meta.uid() != uid {
        return Err(format!(
            "{} must be a regular file owned by you.",
            dest.display()
        ));
    }
    let mode = meta.mode() & 0o777;
    if mode != 0o755 {
        return Err(format!(
            "{} has unexpected permissions {:04o} (expected 0755).",
            dest.display(),
            mode
        ));
    }

    // On Linux, another thread spawning a subprocess while `tmp` was open for writing can briefly
    // trigger `ETXTBSY` (`ExecutableFileBusy`) right after rename; retry briefly only for that.
    let mut attempt = 0;
    let check = loop {
        match Command::new(&dest)
            .arg("--check")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
        {
            Ok(status) => break status,
            Err(e) if e.kind() == io::ErrorKind::ExecutableFileBusy && attempt < 5 => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                return Err(format!(
                    "{} cannot be executed (directory may be mounted noexec): {e}",
                    dest.display()
                ));
            }
            Err(e) => return Err(format!("running {} --check: {e}", dest.display())),
        }
    };
    if !check.success() {
        return Err(format!(
            "{} failed its self-check (exit {}).",
            dest.display(),
            check
        ));
    }

    Ok(dest)
}

/// Installs Flatpak integration for a single allowlisted `app_id`.
///
/// When `expected` is `Some` (GUI confirmation dialog), verifies that neither the proxy state nor
/// the override file changed since the dialog was shown before modifying anything.
pub fn install_flatpak(
    home: &Path,
    app_id: &str,
    expected: Option<&InstallExpectation>,
) -> Result<InstallOutcome, String> {
    let browser = find_allowed(home, app_id)
        .ok_or_else(|| format!("{app_id} is not a supported Flatpak browser."))?;
    if !is_flatpak_installed(app_id) {
        return Err(format!("{} ({app_id}) isn't installed in Flatpak.", browser.name));
    }
    let uses_proxy = browser.firefox && firefox_proxy_active(home);
    if let Some(exp) = expected
        && exp.uses_proxy != uses_proxy
    {
        return Err(
            "Flatpak configuration changed while the dialog was open; review it again.".into(),
        );
    }
    if uses_proxy {
        let host = hosts::host_binary(home)?;
        install_proxy(home, &browser, &host)?;
        return Ok(InstallOutcome {
            browser,
            used_proxy: true,
        });
    }
    let relay_source = find_relay_source().ok_or_else(|| {
        format!(
            "{RELAY_BINARY} isn't installed next to passGUI. Install passGUI from its package, or build it with cargo."
        )
    })?;
    install_override(
        home,
        &browser,
        &relay_source,
        expected.map(|e| e.existing_override.as_deref()),
    )?;
    Ok(InstallOutcome {
        browser,
        used_proxy: false,
    })
}

fn install_proxy(home: &Path, browser: &FlatpakBrowser, host: &Path) -> Result<(), String> {
    let manifest_path = browser.effective_manifest_path(home, true);
    write_atomic(&manifest_path, &hosts::manifest(host, true))
        .map_err(|e| format!("{}: {e}", browser.name))
}

/// Order: verify snapshot → stage relay binary → write surgical override → write manifest.
/// If writing the manifest fails, rolls back the override and reports any rollback error.
fn install_override(
    home: &Path,
    browser: &FlatpakBrowser,
    relay_source: &Path,
    expected_override: Option<Option<&str>>,
) -> Result<(), String> {
    let override_path = browser.override_path(home);
    let previous_override = fs::read_to_string(&override_path).ok();
    if let Some(exp) = expected_override
        && previous_override.as_deref() != exp
    {
        return Err(
            "Flatpak override changed while the dialog was open; review it again.".into(),
        );
    }

    let relay = stage_relay(home, relay_source)?;

    let updated_override = apply_override_ini(previous_override.as_deref());
    write_atomic(&override_path, &updated_override)?;

    let manifest_path = browser.manifest_path();
    if let Err(e) = write_atomic(&manifest_path, &hosts::manifest(&relay, browser.firefox)) {
        let rollback_err = match previous_override {
            Some(prev) => write_atomic(&override_path, &prev).err(),
            None => fs::remove_file(&override_path).err().map(|re| re.to_string()),
        };
        return match rollback_err {
            Some(re) => Err(format!(
                "{}: {e} (also failed to roll back {}: {re})",
                browser.name,
                override_path.display()
            )),
            None => Err(format!("{}: {e}", browser.name)),
        };
    }

    Ok(())
}

/// Surgically removes passGUI's manifest and (in override mode) only passGUI's two override tokens
/// for `app_id`. Leaves `passgui-native-relay` intact (it belongs to passGUI).
pub fn uninstall_flatpak(home: &Path, app_id: &str) -> Result<FlatpakBrowser, String> {
    let browser = find_allowed(home, app_id)
        .ok_or_else(|| format!("{app_id} is not a supported Flatpak browser."))?;
    let uses_proxy = browser.firefox && firefox_proxy_active(home);
    uninstall_browser(home, &browser, uses_proxy)?;
    Ok(browser)
}

fn uninstall_browser(home: &Path, browser: &FlatpakBrowser, uses_proxy: bool) -> Result<(), String> {
    let manifest = browser.effective_manifest_path(home, uses_proxy);
    if manifest.is_file() {
        fs::remove_file(&manifest).map_err(|e| format!("{}: {e}", browser.name))?;
    }

    if !uses_proxy {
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
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_fake_relay(dir: &Path) -> PathBuf {
        let p = dir.join("src-relay");
        fs::write(&p, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    #[test]
    fn derive_state_covers_every_branch() {
        let valid_ov = apply_override_ini(None);
        assert_eq!(derive_state(false, None, false), FlatpakState::NotEnabled);
        assert_eq!(
            derive_state(false, Some(&valid_ov), false),
            FlatpakState::NotEnabled
        );
        assert_eq!(
            derive_state(true, Some(&valid_ov), false),
            FlatpakState::Enabled
        );
        assert_eq!(derive_state(true, None, false), FlatpakState::NeedsUpdate);
        assert_eq!(
            derive_state(true, Some("[Context]\nfilesystems=xdg-run/passgui:ro;\n"), false),
            FlatpakState::NeedsUpdate
        );
        assert_eq!(
            derive_state(false, None, true),
            FlatpakState::Proxy { registered: false }
        );
        assert_eq!(
            derive_state(true, None, true),
            FlatpakState::Proxy { registered: true }
        );
    }

    #[test]
    fn ini_apply_creates_and_is_idempotent() {
        let first = apply_override_ini(None);
        assert_eq!(
            first,
            "[Context]\nfilesystems=xdg-run/passgui:ro;xdg-data/passgui/native-host:ro;\n"
        );
        assert!(has_override_tokens(&first));
        assert_eq!(apply_override_ini(Some(&first)), first);
    }

    #[test]
    fn ini_apply_and_remove_preserve_user_writable_token_and_other_settings() {
        let existing = "\
# user comment
[Context]
sockets=wayland;
filesystems=xdg-download;xdg-run/passgui;

[Environment]
MOZ_ENABLE_WAYLAND=1
";
        let updated = apply_override_ini(Some(existing));
        assert!(updated.contains("# user comment"));
        assert!(updated.contains("sockets=wayland;"));
        assert!(updated.contains("MOZ_ENABLE_WAYLAND=1"));
        assert!(updated.contains(
            "filesystems=xdg-download;xdg-run/passgui;xdg-run/passgui:ro;xdg-data/passgui/native-host:ro;"
        ));
        assert!(has_override_tokens(&updated));

        // Round-trip uninstall restores the user's original tokens byte-for-byte.
        let restored = remove_override_ini(&updated).unwrap();
        assert_eq!(restored, existing);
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
        // Guard against `--nofilesystem`-style negation tokens (`!xdg-run/passgui`).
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
    fn override_diff_matches_real_apply_override_ini_output() {
        let cases: [Option<&str>; 4] = [
            None,
            Some("[Context]\nsockets=wayland;\n"),
            Some("[Context]\nfilesystems=xdg-download;\n"),
            Some("[Context]\nfilesystems=xdg-download;xdg-run/passgui;\n"),
        ];
        for existing in cases {
            let after = apply_override_ini(existing);
            let diff = override_diff(existing);
            // Every `+ ` line in the diff must appear verbatim in `apply_override_ini`, and no
            // pseudo-syntax like `filesystems+=` may appear.
            assert!(!diff.contains("filesystems+="), "pseudo-syntax in {diff}");
            for line in diff.lines() {
                if let Some(added) = line.strip_prefix("+ ") {
                    assert!(
                        after.lines().any(|l| l == added),
                        "added line {added:?} missing from real output:\n{after}"
                    );
                } else if let Some(removed) = line.strip_prefix("- ") {
                    assert!(
                        existing.unwrap_or("").lines().any(|l| l == removed),
                        "removed line {removed:?} missing from input"
                    );
                }
            }
        }
    }

    #[test]
    fn temp_sibling_preserves_dotted_app_id() {
        let p = Path::new("/tmp/overrides/com.google.Chrome");
        let tmp = temp_sibling(p);
        let name = tmp.file_name().unwrap().to_str().unwrap();
        assert!(name.starts_with(".com.google.Chrome.passgui-"));
        assert!(name.ends_with(".tmp"));
    }

    #[test]
    fn rejects_unknown_app_id_even_if_var_app_dir_exists() {
        let home = tempfile::tempdir().unwrap();
        fs::create_dir_all(home.path().join(".var/app/evil.App/config")).unwrap();
        let err = install_flatpak(home.path(), "evil.App", None).unwrap_err();
        assert!(err.contains("not a supported Flatpak browser"));
    }

    #[test]
    fn install_and_surgical_uninstall_preserves_user_override() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let fake_relay = make_fake_relay(h);
        let browser = find_allowed(h, "com.google.Chrome").unwrap();

        let ov_path = browser.override_path(h);
        fs::create_dir_all(ov_path.parent().unwrap()).unwrap();
        let initial = "[Context]\nsockets=wayland;\nfilesystems=xdg-run/passgui;\n";
        fs::write(&ov_path, initial).unwrap();

        install_override(h, &browser, &fake_relay, Some(Some(initial))).unwrap();
        assert!(browser.manifest_path().is_file());
        assert!(relay_dest_path(h).is_file());
        let ov = fs::read_to_string(&ov_path).unwrap();
        assert!(ov.contains("sockets=wayland;"));
        assert!(has_override_tokens(&ov));

        uninstall_browser(h, &browser, false).unwrap();
        assert!(!browser.manifest_path().is_file());
        assert!(relay_dest_path(h).is_file());
        assert_eq!(fs::read_to_string(&ov_path).unwrap(), initial);
    }

    #[test]
    fn install_rolls_back_override_when_manifest_write_fails() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let fake_relay = make_fake_relay(h);
        let brave = find_allowed(h, "com.brave.Browser").unwrap();

        // Make hosts_dir a regular file so manifest creation fails.
        fs::create_dir_all(brave.hosts_dir.parent().unwrap()).unwrap();
        fs::write(&brave.hosts_dir, "blocker").unwrap();

        let err = install_override(h, &brave, &fake_relay, Some(None)).unwrap_err();
        assert!(err.contains("Brave (Flatpak)"), "unexpected error: {err}");
        assert!(
            !brave.override_path(h).exists(),
            "override must be rolled back when manifest write fails"
        );
    }

    #[test]
    fn install_aborts_when_override_drifted_after_preview() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let fake_relay = make_fake_relay(h);
        let chrome = find_allowed(h, "com.google.Chrome").unwrap();

        let ov_path = chrome.override_path(h);
        fs::create_dir_all(ov_path.parent().unwrap()).unwrap();
        fs::write(&ov_path, "[Context]\nsockets=x11;\n").unwrap();

        // Dialog previewed `None`, but the file changed on disk before clicking Apply.
        let err = install_override(h, &chrome, &fake_relay, Some(None)).unwrap_err();
        assert!(err.contains("changed while the dialog was open"));
        assert!(!chrome.manifest_path().is_file());
    }

    #[test]
    fn firefox_proxy_install_and_uninstall_round_trip() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let firefox = find_allowed(h, "org.mozilla.firefox").unwrap();
        let fake_host = h.join("passgui-native-host");
        fs::write(&fake_host, b"").unwrap();

        let manifest = firefox.effective_manifest_path(h, true);
        assert_eq!(manifest, firefox_host_manifest_path(h));
        assert_eq!(
            derive_state(manifest.is_file(), None, true),
            FlatpakState::Proxy { registered: false }
        );

        install_proxy(h, &firefox, &fake_host).unwrap();
        assert!(manifest.is_file());
        assert!(!firefox.override_path(h).exists());
        assert_eq!(
            derive_state(manifest.is_file(), None, true),
            FlatpakState::Proxy { registered: true }
        );

        uninstall_browser(h, &firefox, true).unwrap();
        assert!(!manifest.is_file());
        assert_eq!(
            derive_state(manifest.is_file(), None, true),
            FlatpakState::Proxy { registered: false }
        );
    }
}
