//! What each entry is for, kept locally so the browser integration can find entries without
//! decrypting the store: the hosts of its `url:` lines and its passkey's rpId and credential.
//!
//! Records are written whenever passGUI decrypts or saves an entry, so keeping the index costs
//! no extra decryption. An entry changed elsewhere (`pass git pull`, `pass edit`) has a newer
//! mtime than its record; lookups treat it as "may match" until it is decrypted again. Entries
//! under `passkeys/<rpId>/`, and entries whose path names the site, match without a record.
//!
//! The file (`~/.config/passgui/sites.json`, mode 0600) holds no secrets, but it does list the
//! sites (and usernames) behind entries whose paths don't name them.

use crate::config::AppConfig;
use crate::pass_format::ParsedEntry;
use crate::passkey::origin::registrable_domain;
use crate::vault::VaultEntryMeta;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// The folder standalone passkeys go in: `passkeys/<rpId>/<user>`.
pub const PASSKEY_FOLDER: &str = "passkeys";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteIndex {
    /// Keyed by the store's canonical path, so switching stores keeps each one's records.
    #[serde(default)]
    stores: BTreeMap<String, StoreIndex>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreIndex {
    /// Keyed by entry path (`websites/github.com`, no `.gpg`).
    #[serde(default)]
    pub entries: BTreeMap<String, IndexedEntry>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexedEntry {
    /// The `.gpg` file's mtime when the record was made.
    pub modified_unix: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hosts: Vec<String>,
    /// The entry's `login:`, to tell apart several logins for one site.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passkey: Option<IndexedPasskey>,
    /// The entry has a one-time code (`otpauth://` or `totp:`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub otp: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexedPasskey {
    pub rp_id: String,
    pub credential_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_name: Option<String>,
    pub algorithm: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<String>,
}

/// An entry that holds, or may hold, a passkey for the rpId asked about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PasskeyCandidate {
    pub path: String,
    /// The account name to show: the passkey's, else the entry's file name.
    pub user_name: String,
    /// `None` until the entry is decrypted: it is under `passkeys/<rpId>/` but not indexed, or it
    /// changed since it was.
    pub credential_id: Option<String>,
}

impl SiteIndex {
    pub fn path() -> Option<PathBuf> {
        AppConfig::config_path().map(|p| p.with_file_name("sites.json"))
    }

    pub fn load() -> Self {
        Self::path()
            .map(|p| Self::load_from(&p))
            .unwrap_or_default()
    }

    /// A missing or unreadable index is an empty one: it is rebuilt as entries are opened.
    /// Stores that no longer exist are dropped.
    pub fn load_from(path: &Path) -> Self {
        let mut index: Self = fs::read_to_string(path)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        index.stores.retain(|dir, _| Path::new(dir).is_dir());
        index
    }

    pub fn save(&self) -> Result<(), String> {
        match Self::path() {
            Some(path) => self.save_to(&path),
            None => Ok(()),
        }
    }

    /// Writes atomically (a temporary file, then a rename), readable only by the user.
    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let data = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        let tmp = path.with_extension("json.tmp");
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&tmp).map_err(|e| e.to_string())?;
        file.write_all(data.as_bytes()).map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        fs::rename(&tmp, path).map_err(|e| e.to_string())
    }

    pub fn store(&self, store_dir: &Path) -> Option<&StoreIndex> {
        self.stores.get(&store_key(store_dir))
    }

    pub fn store_mut(&mut self, store_dir: &Path) -> &mut StoreIndex {
        self.stores.entry(store_key(store_dir)).or_default()
    }
}

fn store_key(store_dir: &Path) -> String {
    fs::canonicalize(store_dir)
        .unwrap_or_else(|_| store_dir.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

impl StoreIndex {
    /// Records what a just-decrypted or just-saved entry is for. An entry with no URL and no
    /// passkey leaves no record.
    pub fn record(&mut self, path: &str, modified_unix: u64, entry: &ParsedEntry) {
        let mut hosts: Vec<String> = entry.urls.iter().filter_map(|u| url_host(u)).collect();
        hosts.sort();
        hosts.dedup();
        let passkey = entry
            .passkey
            .as_ref()
            .filter(|p| !p.rp_id.is_empty() && !p.credential_id.is_empty())
            .map(|p| IndexedPasskey {
                rp_id: p.rp_id.clone(),
                credential_id: p.credential_id.clone(),
                user_name: p.user_name.clone(),
                algorithm: p.algorithm.clone(),
                created: p.created.clone(),
            });
        if hosts.is_empty() && passkey.is_none() {
            self.entries.remove(path);
        } else {
            self.entries.insert(
                path.to_owned(),
                IndexedEntry {
                    modified_unix,
                    hosts,
                    username: entry.username.clone(),
                    passkey,
                    otp: entry.totp.is_some(),
                },
            );
        }
    }

    pub fn forget(&mut self, path: &str) {
        self.entries.remove(path);
    }

    /// Follows a `pass mv`. The record stays current only if the move kept the file's mtime,
    /// which `pass mv` does.
    pub fn rename(&mut self, from: &str, to: &str) {
        if let Some(record) = self.entries.remove(from) {
            self.entries.insert(to.to_owned(), record);
        }
    }

    /// Drops the records of entries that no longer exist.
    pub fn retain_existing(&mut self, entries: &[VaultEntryMeta]) {
        let existing: std::collections::HashSet<&str> =
            entries.iter().map(|e| e.path.as_str()).collect();
        self.entries
            .retain(|path, _| existing.contains(path.as_str()));
    }

    /// The entry holding the passkey with this base64url credential ID, if indexed.
    pub fn find_credential(&self, credential_id: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|(_, e)| {
                e.passkey
                    .as_ref()
                    .is_some_and(|p| p.credential_id == credential_id)
            })
            .map(|(path, _)| path.as_str())
    }

    /// Entries that hold, or may hold, a passkey for `rp_id`, in vault order.
    pub fn passkey_candidates(
        &self,
        rp_id: &str,
        entries: &[VaultEntryMeta],
    ) -> Vec<PasskeyCandidate> {
        let folder = format!("{PASSKEY_FOLDER}/{rp_id}/");
        entries
            .iter()
            .filter_map(|meta| {
                let record = self.entries.get(&meta.path);
                let indexed = record
                    .and_then(|r| r.passkey.as_ref())
                    .filter(|p| p.rp_id == rp_id);
                let current = record.is_some_and(|r| r.modified_unix == meta.modified_unix);
                if indexed.is_none() && !meta.path.starts_with(&folder) {
                    return None;
                }
                Some(PasskeyCandidate {
                    path: meta.path.clone(),
                    user_name: indexed
                        .and_then(|p| p.user_name.clone())
                        .unwrap_or_else(|| meta.name.clone()),
                    credential_id: indexed.filter(|_| current).map(|p| p.credential_id.clone()),
                })
            })
            .collect()
    }

    /// Entries for a page on `host`, in vault order: those with a URL on the same site
    /// (registrable domain), and those with a path segment naming it (`websites/github.com`,
    /// `github.com/alice`), as browserpass matches.
    pub fn login_candidates(&self, host: &str, entries: &[VaultEntryMeta]) -> Vec<String> {
        let host = host.to_ascii_lowercase();
        let Some(site) = registrable_domain(&host).map(str::to_owned) else {
            return Vec::new();
        };
        let same_site = |h: &str| registrable_domain(h) == Some(site.as_str());
        entries
            .iter()
            .filter(|meta| {
                let by_url = self
                    .entries
                    .get(&meta.path)
                    .is_some_and(|r| r.hosts.iter().any(|h| same_site(h)));
                // A segment names a site when it's a hostname: it has a dot, or is localhost.
                let by_path = meta.path.split('/').any(|seg| {
                    let seg = seg.to_ascii_lowercase();
                    (seg.contains('.') || seg == "localhost") && same_site(&seg)
                });
                by_url || by_path
            })
            .map(|meta| meta.path.clone())
            .collect()
    }
}

/// A free path for a new standalone passkey: `passkeys/<rpId>/<account>`, with `-2`, `-3`… added
/// while `taken` says the path is in use. The account name can't climb out of the folder.
pub fn unique_passkey_path(
    rp_id: &str,
    account: Option<&str>,
    taken: impl Fn(&str) -> bool,
) -> String {
    let name: String = account
        .unwrap_or("passkey")
        .chars()
        .map(|c| {
            if c == '/' || c == '\\' || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .take(64)
        .collect();
    let name = name.trim().trim_start_matches('.');
    let name = if name.is_empty() { "passkey" } else { name };
    let base = format!("{PASSKEY_FOLDER}/{rp_id}/{name}");
    if !taken(&base) {
        return base;
    }
    (2..)
        .map(|n| format!("{base}-{n}"))
        .find(|p| !taken(p))
        .expect("an unused path")
}

/// The lowercase host of a `url:` value, with or without a scheme: `https://user@Login.GitHub.com:
/// 443/x` and `github.com/login` both give a host.
pub fn url_host(url: &str) -> Option<String> {
    let rest = url.trim();
    let rest = rest.split_once("://").map_or(rest, |(_, r)| r);
    let authority = rest.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = if host_port.starts_with('[') {
        host_port
    } else {
        host_port.split(':').next()?
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    ((!host.is_empty() && host.contains('.')) || host == "localhost").then_some(host)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(path: &str, modified_unix: u64) -> VaultEntryMeta {
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        VaultEntryMeta {
            path: path.to_owned(),
            name: name.to_owned(),
            folder: folder.to_owned(),
            modified_unix,
        }
    }

    const PASSKEY: &str = "passkeyRpId: github.com\npasskeyUserName: alice\npasskeyUserHandle: dQ\npasskeyCredentialId: Y3JlZA\npasskeyAlgorithm: ES256\npasskeyKey: aw\n";

    #[test]
    fn hosts_of_url_lines() {
        assert_eq!(
            url_host("https://user@Login.GitHub.com:443/x?y"),
            Some("login.github.com".into())
        );
        assert_eq!(url_host("github.com/login"), Some("github.com".into()));
        assert_eq!(url_host("http://localhost:8080"), Some("localhost".into()));
        assert_eq!(url_host("not a url"), None);
        assert_eq!(url_host(""), None);
    }

    #[test]
    fn records_hosts_and_passkeys_and_forgets_entries_with_neither() {
        let mut idx = StoreIndex::default();
        let entry = ParsedEntry::parse(&format!(
            "pw\nurl: https://github.com/login\nurl: https://www.github.com\n{PASSKEY}"
        ));
        idx.record("dev/gh", 10, &entry);
        let rec = &idx.entries["dev/gh"];
        assert_eq!(rec.hosts, vec!["github.com", "www.github.com"]);
        assert_eq!(rec.username, None);
        assert_eq!(rec.passkey.as_ref().unwrap().credential_id, "Y3JlZA");
        assert_eq!(idx.find_credential("Y3JlZA"), Some("dev/gh"));

        idx.record("dev/gh", 11, &ParsedEntry::parse("pw\nlogin: bob\n"));
        assert!(idx.entries.is_empty());
    }

    #[test]
    fn passkey_candidates_come_from_the_index_and_the_passkeys_folder() {
        let mut idx = StoreIndex::default();
        idx.record(
            "web/github",
            10,
            &ParsedEntry::parse(&format!("pw\n{PASSKEY}")),
        );
        idx.record(
            "web/changed",
            10,
            &ParsedEntry::parse(&format!("pw\n{PASSKEY}")),
        );
        let vault = [
            meta("passkeys/github.com/bob", 5),
            meta("passkeys/gitlab.com/carol", 5),
            meta("web/changed", 99),
            meta("web/github", 10),
            meta("web/other", 10),
        ];
        let got = idx.passkey_candidates("github.com", &vault);
        assert_eq!(
            got,
            vec![
                PasskeyCandidate {
                    path: "passkeys/github.com/bob".into(),
                    user_name: "bob".into(),
                    credential_id: None,
                },
                PasskeyCandidate {
                    path: "web/changed".into(),
                    user_name: "alice".into(),
                    credential_id: None,
                },
                PasskeyCandidate {
                    path: "web/github".into(),
                    user_name: "alice".into(),
                    credential_id: Some("Y3JlZA".into()),
                },
            ]
        );
        assert!(idx.passkey_candidates("example.com", &vault).is_empty());
    }

    #[test]
    fn login_candidates_match_the_site_by_url_or_path() {
        let mut idx = StoreIndex::default();
        idx.record(
            "work/sso",
            1,
            &ParsedEntry::parse("pw\nurl: https://accounts.github.com\n"),
        );
        let vault = [
            meta("websites/github.com", 1),
            meta("github.com/alice", 1),
            meta("work/sso", 1),
            meta("websites/notgithub.com", 1),
            meta("websites/github", 1),
            meta("websites/gitlab.com", 1),
        ];
        assert_eq!(
            idx.login_candidates("login.GitHub.com", &vault),
            vec!["websites/github.com", "github.com/alice", "work/sso"]
        );
        assert!(idx.login_candidates("co.uk", &vault).is_empty());
    }

    #[test]
    fn login_candidates_match_localhost_by_path() {
        let idx = StoreIndex::default();
        let vault = [
            meta("websites/localhost", 1),
            meta("dev/app.localhost/alice", 1),
            meta("websites/localhost.example.com", 1),
            meta("notes/localhostess", 1),
        ];
        let both = vec!["websites/localhost", "dev/app.localhost/alice"];
        assert_eq!(idx.login_candidates("localhost", &vault), both);
        assert_eq!(idx.login_candidates("app.localhost", &vault), both);
    }

    #[test]
    fn rename_retain_and_store_keys() {
        let mut index = SiteIndex::default();
        let dir = tempfile::tempdir().unwrap();
        let store = index.store_mut(dir.path());
        store.record("a", 1, &ParsedEntry::parse("pw\nurl: https://a.example\n"));
        store.record("b", 1, &ParsedEntry::parse("pw\nurl: https://b.example\n"));
        store.rename("a", "c");
        store.retain_existing(&[meta("c", 1)]);
        assert_eq!(store.entries.keys().collect::<Vec<_>>(), ["c"]);
        assert!(index.store(dir.path()).is_some());
        assert!(index.store(Path::new("/elsewhere")).is_none());
    }

    #[test]
    fn saves_atomically_and_privately() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("passgui").join("sites.json");
        let mut index = SiteIndex::default();
        index.store_mut(dir.path()).record(
            "web/gh",
            7,
            &ParsedEntry::parse(&format!("pw\n{PASSKEY}")),
        );
        index.save_to(&path).unwrap();
        assert_eq!(SiteIndex::load_from(&path), index);
        assert!(!path.with_extension("json.tmp").exists());
        let text = fs::read_to_string(&path).unwrap();
        assert!(
            !text.contains("passkeyKey") && !text.contains("\"aw\""),
            "no key material: {text}"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        assert_eq!(
            SiteIndex::load_from(&dir.path().join("missing.json")),
            SiteIndex::default()
        );

        let gone = dir.path().join("gone-store");
        fs::create_dir(&gone).unwrap();
        index
            .store_mut(&gone)
            .record("x", 1, &ParsedEntry::parse("pw\nurl: https://x.example\n"));
        index.save_to(&path).unwrap();
        fs::remove_dir(&gone).unwrap();
        let reloaded = SiteIndex::load_from(&path);
        assert!(reloaded.store(dir.path()).is_some());
        assert_eq!(
            reloaded.stores.len(),
            1,
            "a deleted store's records are dropped"
        );
    }
}
