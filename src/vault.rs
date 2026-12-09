use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::UNIX_EPOCH;
use zeroize::Zeroizing;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VaultEntryMeta {
    pub path: String,
    pub name: String,
    pub folder: String,
    pub modified_unix: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderCount {
    pub path: String,
    pub name: String,
    pub depth: usize,
    pub count: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitStatus {
    pub is_repo: bool,
    pub branch: String,
    pub dirty_count: usize,
    pub ahead: usize,
    pub behind: usize,
    /// The branch tracks a remote one, so pushes back the store up.
    pub has_upstream: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrepMatch {
    pub path: String,
    pub snippet: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortMode {
    #[default]
    NameAsc,
    NameDesc,
    RecentlyModified,
}

impl SortMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::NameAsc => "A-Z",
            Self::NameDesc => "Z-A",
            Self::RecentlyModified => "Recent",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::NameAsc => Self::NameDesc,
            Self::NameDesc => Self::RecentlyModified,
            Self::RecentlyModified => Self::NameAsc,
        }
    }
}

#[derive(Clone, Debug)]
pub struct PassBackend {
    store_dir: PathBuf,
    gnupg_home: Option<PathBuf>,
}

impl PassBackend {
    pub fn new(store_dir: PathBuf, gnupg_home: Option<PathBuf>) -> Self {
        Self {
            store_dir,
            gnupg_home,
        }
    }

    pub fn from_env(override_store: Option<PathBuf>) -> Self {
        let store_dir = override_store
            .or_else(|| {
                std::env::var("PASSWORD_STORE_DIR")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
                    .map(PathBuf::from)
            })
            .unwrap_or_else(|| {
                let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
                PathBuf::from(home).join(".password-store")
            });
        let gnupg_home = std::env::var("GNUPGHOME")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from);
        Self {
            store_dir,
            gnupg_home,
        }
    }

    pub fn store_dir(&self) -> &Path {
        &self.store_dir
    }

    /// The same GnuPG home with another store.
    pub fn with_store(&self, store_dir: PathBuf) -> Self {
        Self {
            store_dir,
            gnupg_home: self.gnupg_home.clone(),
        }
    }

    fn pass_cmd(&self) -> Command {
        let mut cmd = self.gpg_cmd("pass");
        cmd.env("PASSWORD_STORE_DIR", &self.store_dir);
        cmd
    }

    /// `program` (`gpg`, `gpgconf`, `gpg-connect-agent`, ...) run against this store's GNUPGHOME.
    pub fn gpg_cmd(&self, program: &str) -> Command {
        let mut cmd = tool_cmd(program);
        if let Some(gpg) = &self.gnupg_home {
            cmd.env("GNUPGHOME", gpg);
        }
        cmd
    }

    /// Zero-decryption filesystem walk for `*.gpg` entries, matching `pass` rules.
    pub fn list_entries(&self) -> Result<Vec<VaultEntryMeta>, String> {
        list_store(&self.store_dir)
    }

    pub fn show(&self, entry_path: &str) -> Result<Zeroizing<String>, String> {
        let output = self
            .pass_cmd()
            .args(["show", "--", entry_path])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("failed to run pass show: {e}"))?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            return Err(if err.is_empty() {
                format!("pass show failed with status {}", output.status)
            } else {
                err
            });
        }
        let text = String::from_utf8(output.stdout)
            .map_err(|_| "decrypted entry is not valid UTF-8".to_owned())?;
        Ok(Zeroizing::new(text))
    }

    pub fn insert_multiline(
        &self,
        entry_path: &str,
        content: &str,
        force: bool,
    ) -> Result<(), String> {
        let mut cmd = self.pass_cmd();
        cmd.arg("insert").arg("-m");
        if force {
            cmd.arg("-f");
        }
        cmd.arg("--").arg(entry_path);
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("failed to run pass insert: {e}"))?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(content.as_bytes())
                .map_err(|e| format!("failed writing entry to pass stdin: {e}"))?;
        }
        let output = child
            .wait_with_output()
            .map_err(|e| format!("failed waiting on pass insert: {e}"))?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            return Err(if err.is_empty() {
                format!("pass insert failed with status {}", output.status)
            } else {
                err
            });
        }
        Ok(())
    }

    pub fn move_entry(&self, old_path: &str, new_path: &str) -> Result<(), String> {
        let output = self
            .pass_cmd()
            .args(["mv", "-f", "--", old_path, new_path])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("failed to run pass mv: {e}"))?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            return Err(if err.is_empty() {
                format!("pass mv failed with status {}", output.status)
            } else {
                err
            });
        }
        Ok(())
    }

    pub fn copy_entry(&self, src_path: &str, dst_path: &str) -> Result<(), String> {
        let output = self
            .pass_cmd()
            .args(["cp", "-f", "--", src_path, dst_path])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("failed to run pass cp: {e}"))?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            return Err(if err.is_empty() {
                format!("pass cp failed with status {}", output.status)
            } else {
                err
            });
        }
        Ok(())
    }

    pub fn remove_entry(&self, entry_path: &str) -> Result<(), String> {
        let output = self
            .pass_cmd()
            .args(["rm", "-f", "--", entry_path])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("failed to run pass rm: {e}"))?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            return Err(if err.is_empty() {
                format!("pass rm failed with status {}", output.status)
            } else {
                err
            });
        }
        Ok(())
    }

    pub fn grep(&self, query: &str) -> Result<Vec<GrepMatch>, String> {
        let q = query.trim();
        if q.is_empty() {
            return Ok(Vec::new());
        }
        let output = self
            .pass_cmd()
            .args(["grep", "-i", "--", q])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("failed to run pass grep: {e}"))?;
        // pass grep exits 0 even if no matches, or 1 if grep finds none.
        let stdout = strip_ansi(&String::from_utf8_lossy(&output.stdout));
        let mut matches = Vec::new();
        let mut current_path: Option<String> = None;
        for line in stdout.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(path) = trimmed.strip_suffix(':')
                && !line.starts_with(' ')
                && !line.starts_with('\t')
            {
                current_path = Some(path.to_owned());
            } else if let Some(path) = &current_path {
                matches.push(GrepMatch {
                    path: path.clone(),
                    snippet: trimmed.to_owned(),
                });
            }
        }
        Ok(matches)
    }

    pub fn git_status(&self) -> GitStatus {
        if !self.store_dir.join(".git").exists() {
            return GitStatus::default();
        }
        let Ok(output) = self
            .pass_cmd()
            .args(["git", "status", "--porcelain", "-b"])
            .stdin(Stdio::null())
            .output()
        else {
            return GitStatus {
                is_repo: true,
                ..Default::default()
            };
        };
        if !output.status.success() {
            return GitStatus {
                is_repo: true,
                ..Default::default()
            };
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        let mut status = GitStatus {
            is_repo: true,
            branch: "main".into(),
            ..Default::default()
        };
        for (idx, line) in stdout.lines().enumerate() {
            if idx == 0
                && let Some(rest) = line.strip_prefix("## ")
            {
                let branch_part = rest.split("...").next().unwrap_or(rest);
                status.branch = branch_part.trim().to_owned();
                status.has_upstream = rest.contains("...");
                if let Some(bracket) = rest.split('[').nth(1) {
                    for token in bracket.trim_end_matches(']').split(',') {
                        let t = token.trim();
                        if let Some(n) = t.strip_prefix("ahead ") {
                            status.ahead = n.parse().unwrap_or(0);
                        } else if let Some(n) = t.strip_prefix("behind ") {
                            status.behind = n.parse().unwrap_or(0);
                        }
                    }
                }
            } else if !line.trim().is_empty() {
                status.dirty_count += 1;
            }
        }
        status
    }

    pub fn git_pull(&self) -> Result<String, String> {
        let output = self
            .pass_cmd()
            .args(["git", "pull"])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("failed to run pass git pull: {e}"))?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    pub fn git_push(&self) -> Result<String, String> {
        let output = self
            .pass_cmd()
            .args(["git", "push"])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("failed to run pass git push: {e}"))?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    /// Reloads gpg-agent, which flushes every passphrase it has cached and rereads its config.
    pub fn lock_gpg_agent(&self) -> Result<(), String> {
        let output = self
            .gpg_cmd("gpgconf")
            .args(["--reload", "gpg-agent"])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("failed to run gpgconf: {e}"))?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
        }
        Ok(())
    }
}

/// Builds a `Command` for an external tool (`pass`, `gpgconf`), making sure the usual
/// package-manager prefixes are on its `PATH`.
///
/// GUI apps launched from Finder, the Dock or Spotlight on macOS inherit launchd's minimal
/// `PATH` (`/usr/bin:/bin:/usr/sbin:/sbin`), which misses Homebrew and MacPorts. `pass` is a
/// bash script that also needs `gpg`, `git` and `tree` from those prefixes, so the augmented
/// `PATH` is set on the child itself, which is also where `Command` resolves the program.
pub fn tool_cmd(program: &str) -> Command {
    let mut cmd = Command::new(program);
    if let Some(path) = augmented_path(std::env::var_os("PATH")) {
        cmd.env("PATH", path);
    }
    cmd
}

/// Extra directories appended to `PATH` for spawned tools, in lookup order.
pub const EXTRA_TOOL_DIRS: &[&str] = if cfg!(target_os = "macos") {
    &[
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/opt/local/bin",
        "/usr/local/MacGPG2/bin",
    ]
} else {
    &["/usr/local/bin"]
};

/// Returns `current` with any missing [`EXTRA_TOOL_DIRS`] appended, or `None` when nothing
/// is missing. Existing entries keep their order and precedence.
pub fn augmented_path(current: Option<std::ffi::OsString>) -> Option<std::ffi::OsString> {
    let mut dirs: Vec<PathBuf> = current
        .as_deref()
        .map(|p| std::env::split_paths(p).collect())
        .unwrap_or_default();
    let mut changed = false;
    for extra in EXTRA_TOOL_DIRS {
        let extra = Path::new(extra);
        if !dirs.iter().any(|d| d == extra) {
            dirs.push(extra.to_path_buf());
            changed = true;
        }
    }
    if !changed {
        return None;
    }
    std::env::join_paths(dirs).ok()
}

/// The entries of the store at `dir`, sorted by path: a filesystem walk, nothing decrypted.
pub fn list_store(dir: &Path) -> Result<Vec<VaultEntryMeta>, String> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    walk_store(dir, dir, &mut out)?;
    out.sort_by_key(|a| a.path.to_ascii_lowercase());
    Ok(out)
}

fn walk_store(root: &Path, dir: &Path, out: &mut Vec<VaultEntryMeta>) -> Result<(), String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("read_dir {}: {e}", dir.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if fname.starts_with('.') {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            walk_store(root, &path, out)?;
        } else if meta.is_file() && fname.ends_with(".gpg") {
            let Ok(rel) = path.strip_prefix(root) else {
                continue;
            };
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            let entry_path = rel_str.trim_end_matches(".gpg").to_owned();
            let (folder, name) = match entry_path.rsplit_once('/') {
                Some((f, n)) => (f.to_owned(), n.to_owned()),
                None => (String::new(), entry_path.clone()),
            };
            let modified_unix = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            out.push(VaultEntryMeta {
                path: entry_path,
                name,
                folder,
                modified_unix,
            });
        }
    }
    Ok(())
}

pub fn build_folder_tree(entries: &[VaultEntryMeta]) -> Vec<FolderCount> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for entry in entries {
        if entry.folder.is_empty() {
            continue;
        }
        let mut acc = String::new();
        for part in entry.folder.split('/') {
            if !acc.is_empty() {
                acc.push('/');
            }
            acc.push_str(part);
            *counts.entry(acc.clone()).or_insert(0) += 1;
        }
    }
    counts
        .into_iter()
        .map(|(path, count)| {
            let depth = path.matches('/').count();
            let name = path.rsplit('/').next().unwrap_or(&path).to_owned();
            FolderCount {
                path,
                name,
                depth,
                count,
            }
        })
        .collect()
}

pub fn filter_and_sort_entries(
    entries: &[VaultEntryMeta],
    folder: Option<&str>,
    query: &str,
    sort: SortMode,
) -> Vec<usize> {
    let q = query.trim().to_ascii_lowercase();
    let mut scored: Vec<(usize, i32)> = entries
        .iter()
        .enumerate()
        .filter(|(_, e)| match folder {
            None => true,
            Some(f) => e.folder == f || e.folder.starts_with(&format!("{f}/")),
        })
        .filter_map(|(idx, e)| {
            if q.is_empty() {
                Some((idx, 0))
            } else {
                fuzzy_score(&e.path.to_ascii_lowercase(), &q).map(|s| (idx, s))
            }
        })
        .collect();

    if !q.is_empty() {
        scored.sort_by(|a, b| {
            b.1.cmp(&a.1)
                .then_with(|| entries[a.0].path.cmp(&entries[b.0].path))
        });
    } else {
        match sort {
            SortMode::NameAsc => scored.sort_by(|a, b| {
                entries[a.0]
                    .name
                    .to_ascii_lowercase()
                    .cmp(&entries[b.0].name.to_ascii_lowercase())
            }),
            SortMode::NameDesc => scored.sort_by(|a, b| {
                entries[b.0]
                    .name
                    .to_ascii_lowercase()
                    .cmp(&entries[a.0].name.to_ascii_lowercase())
            }),
            SortMode::RecentlyModified => scored.sort_by(|a, b| {
                entries[b.0]
                    .modified_unix
                    .cmp(&entries[a.0].modified_unix)
                    .then_with(|| entries[a.0].path.cmp(&entries[b.0].path))
            }),
        }
    }
    scored.into_iter().map(|(i, _)| i).collect()
}

fn fuzzy_score(haystack: &str, needle: &str) -> Option<i32> {
    if let Some(pos) = haystack.find(needle) {
        let bonus = if pos == 0 { 100 } else { 50 };
        return Some(bonus - (pos as i32));
    }
    let mut score = 0i32;
    let mut h_chars = haystack.chars().enumerate();
    let mut last_idx: Option<usize> = None;
    for nc in needle.chars() {
        let mut found = None;
        for (i, hc) in h_chars.by_ref() {
            if hc == nc {
                found = Some(i);
                break;
            }
        }
        let idx = found?;
        if let Some(prev) = last_idx
            && idx == prev + 1
        {
            score += 6;
        } else {
            score += 1;
        }
        last_idx = Some(idx);
    }
    Some(score)
}

fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for nc in chars.by_ref() {
                if nc.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn augmented_path_appends_missing_tool_dirs_once() {
        let base = std::env::join_paths(["/usr/bin", "/bin"]).unwrap();
        let out = augmented_path(Some(base)).expect("extra dirs should be added");
        let dirs: Vec<PathBuf> = std::env::split_paths(&out).collect();
        assert_eq!(dirs[0], PathBuf::from("/usr/bin"));
        assert_eq!(dirs[1], PathBuf::from("/bin"));
        for extra in EXTRA_TOOL_DIRS {
            assert_eq!(dirs.iter().filter(|d| d == &Path::new(extra)).count(), 1);
        }
        // Already complete: nothing to change.
        assert_eq!(augmented_path(Some(out)), None);
    }

    #[test]
    fn builds_folder_tree_and_filters() {
        let entries = vec![
            VaultEntryMeta {
                path: "work/acme-portal".into(),
                name: "acme-portal".into(),
                folder: "work".into(),
                modified_unix: 100,
            },
            VaultEntryMeta {
                path: "work/ops/ssh-prod".into(),
                name: "ssh-prod".into(),
                folder: "work/ops".into(),
                modified_unix: 200,
            },
            VaultEntryMeta {
                path: "personal/mail".into(),
                name: "mail".into(),
                folder: "personal".into(),
                modified_unix: 50,
            },
        ];
        let folders = build_folder_tree(&entries);
        assert_eq!(folders.len(), 3);
        assert_eq!(folders[1].path, "work");
        assert_eq!(folders[1].count, 2);
        assert_eq!(folders[2].path, "work/ops");
        assert_eq!(folders[2].depth, 1);

        let filtered = filter_and_sort_entries(&entries, Some("work"), "ssh", SortMode::NameAsc);
        assert_eq!(filtered, vec![1]);

        let recent = filter_and_sort_entries(&entries, None, "", SortMode::RecentlyModified);
        assert_eq!(recent, vec![1, 0, 2]);
    }
}
