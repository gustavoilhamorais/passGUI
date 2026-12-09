//! Settings → Passkeys: importing passkeys from other password managers, exporting passGUI's,
//! and rebuilding the site index. What to do is worked out on the UI thread from the site index
//! alone (nothing is decrypted to plan); the vault worker decrypts, writes and reports back.

use crate::app_state::{AppState, ModalState};
use crate::pass_format::ParsedEntry;
use crate::passkey::exchange::{self, Format, Found, ImportFile, Skipped};
use crate::site_index::{PASSKEY_FOLDER, StoreIndex, unique_passkey_path};
use crate::vault::PassBackend;
use crate::worker::{WorkerRequest, WorkerResponse};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

/// Exports from password managers are small; a bigger file isn't one.
const MAX_IMPORT_BYTES: u64 = 64 * 1024 * 1024;

/// Where an imported passkey goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportTarget {
    /// A new standalone entry under `passkeys/<rpId>/`.
    NewEntry(String),
    /// The site's login for the same account, which gains the passkey's lines.
    Attach(String),
}

impl ImportTarget {
    pub fn path(&self) -> &str {
        match self {
            Self::NewEntry(p) | Self::Attach(p) => p,
        }
    }
}

#[derive(Clone, Debug)]
pub struct PlannedImport {
    pub found: Found,
    pub target: ImportTarget,
    /// Entries that may hold this passkey already (under `passkeys/<rpId>/` but not indexed):
    /// the worker decrypts them to check before writing.
    pub check: Vec<String>,
    /// Where passGUI already has this passkey; it isn't imported again.
    pub duplicate_of: Option<String>,
}

/// What an import file holds and where each passkey would go, for the user to confirm.
#[derive(Clone, Debug)]
pub struct ImportPreview {
    pub file_name: String,
    pub format: Format,
    pub items: Vec<PlannedImport>,
    pub skipped: Vec<Skipped>,
}

impl ImportPreview {
    /// A preview with made-up passkeys, for `--snap` scenes and UI tests.
    pub fn demo() -> Self {
        let passkey = |rp: &str, user: &str| crate::pass_format::PasskeyFields {
            rp_id: rp.into(),
            rp_name: None,
            user_name: Some(user.into()),
            user_display_name: None,
            user_handle: "ZGVtbw".into(),
            credential_id: format!("{rp}-{user}"),
            algorithm: "ES256".into(),
            key: Zeroizing::new(String::new()),
            created: None,
        };
        let found = |rp: &str, user: &str, warning: Option<&str>| Found {
            passkey: passkey(rp, user),
            url: None,
            title: None,
            warning: warning.map(str::to_owned),
        };
        Self {
            file_name: "bitwarden_export.json".into(),
            format: Format::Bitwarden,
            items: vec![
                PlannedImport {
                    found: found("cloud.example.org", "demo@example.org", None),
                    target: ImportTarget::Attach("work/acme-cloud".into()),
                    check: Vec::new(),
                    duplicate_of: None,
                },
                PlannedImport {
                    found: found(
                        "mail.example.com",
                        "demo",
                        Some(
                            "Bitwarden counted its uses; the site may refuse passGUI's, which aren't counted.",
                        ),
                    ),
                    target: ImportTarget::NewEntry("passkeys/mail.example.com/demo".into()),
                    check: Vec::new(),
                    duplicate_of: None,
                },
                PlannedImport {
                    found: found("git.example.net", "demo", None),
                    target: ImportTarget::NewEntry("passkeys/git.example.net/demo".into()),
                    check: Vec::new(),
                    duplicate_of: Some("passkeys/git.example.net/demo".into()),
                },
            ],
            skipped: vec![Skipped {
                what: "demo on bank.example".into(),
                why: "its key isn't ES256 or Ed25519, the kinds passGUI supports".into(),
            }],
        }
    }

    pub fn importable(&self) -> usize {
        self.items
            .iter()
            .filter(|i| i.duplicate_of.is_none())
            .count()
    }
}

#[derive(Debug, Default)]
pub struct ImportReport {
    /// Records of the entries written, for the site index.
    pub index: StoreIndex,
    pub saved: Vec<String>,
    pub skipped: Vec<Skipped>,
}

#[derive(Debug)]
pub struct ExportReport {
    pub dest: PathBuf,
    pub result: Result<usize, String>,
    pub skipped: Vec<Skipped>,
}

#[derive(Debug)]
pub struct RebuildReport {
    pub index: StoreIndex,
    /// Entries read; their records replace the old ones.
    pub read: Vec<String>,
    pub failed: Vec<String>,
}

/// One passkey, for messages: "alice on github.com".
fn describe(found: &Found) -> String {
    let p = &found.passkey;
    match &p.user_name {
        Some(user) => format!("{user} on {}", p.rp_id),
        None => p.rp_id.clone(),
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn read_limited(path: &Path) -> Result<Zeroizing<Vec<u8>>, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut bytes = Zeroizing::new(Vec::new());
    file.take(MAX_IMPORT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_IMPORT_BYTES {
        return Err("it's too large to be an export".into());
    }
    Ok(bytes)
}

impl AppState {
    fn store_index(&self) -> StoreIndex {
        self.store_dir
            .as_deref()
            .and_then(|d| self.site_index.store(d))
            .cloned()
            .unwrap_or_default()
    }

    /// The file chosen in Settings → Passkeys → Import: read it and show what would happen.
    pub fn open_import_file(&mut self, file: &Path) {
        let name = file.file_name().map_or_else(
            || file.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        let parsed = read_limited(file)
            .map_err(|e| format!("Couldn't read {name}: {e}"))
            .and_then(|bytes| exchange::read(&bytes));
        match parsed {
            Ok(parsed) if parsed.found.is_empty() && parsed.skipped.is_empty() => {
                self.set_toast(format!("No passkeys in {name}"), true);
            }
            Ok(parsed) => {
                let preview = self.plan_import(name, parsed);
                self.modal = Some(ModalState::ImportPasskeys(Box::new(preview)));
            }
            Err(e) => self.set_toast(e, true),
        }
    }

    /// Where each passkey of `file` goes: onto the site's login for the same account when the
    /// index knows exactly one, else a new `passkeys/<rpId>/<account>` entry.
    pub fn plan_import(&self, file_name: String, file: ImportFile) -> ImportPreview {
        let index = self.store_index();
        let exists = |p: &str| self.entries.iter().any(|e| e.path == p);
        let mut planned: HashSet<String> = HashSet::new();
        let mut seen: HashMap<String, String> = HashMap::new();
        let mut items = Vec::new();
        for found in file.found {
            let p = &found.passkey;
            let duplicate_of = index
                .find_credential(&p.credential_id)
                .map(str::to_owned)
                .or_else(|| {
                    seen.get(&p.credential_id)
                        .map(|_| "earlier in this file".to_owned())
                });
            let check = index
                .passkey_candidates(&p.rp_id, &self.entries)
                .into_iter()
                .filter(|c| c.credential_id.is_none())
                .map(|c| c.path)
                .collect();
            let target = match self.attach_target(&index, p, &planned) {
                Some(path) => ImportTarget::Attach(path),
                None => ImportTarget::NewEntry(unique_passkey_path(
                    &p.rp_id,
                    p.user_name.as_deref(),
                    |c| exists(c) || planned.contains(c),
                )),
            };
            if duplicate_of.is_none() {
                planned.insert(target.path().to_owned());
                seen.insert(p.credential_id.clone(), target.path().to_owned());
            }
            items.push(PlannedImport {
                found,
                target,
                check,
                duplicate_of,
            });
        }
        ImportPreview {
            file_name,
            format: file.format,
            items,
            skipped: file.skipped,
        }
    }

    /// The one login for the passkey's site and account that has no passkey yet, if the index
    /// knows of exactly one.
    fn attach_target(
        &self,
        index: &StoreIndex,
        p: &crate::pass_format::PasskeyFields,
        taken: &HashSet<String>,
    ) -> Option<String> {
        let user = p.user_name.as_deref()?.to_lowercase();
        let folder = format!("{PASSKEY_FOLDER}/");
        let mut matches = index
            .login_candidates(&p.rp_id, &self.entries)
            .into_iter()
            .filter(|path| {
                !path.starts_with(&folder)
                    && !taken.contains(path)
                    && index.entries.get(path).is_some_and(|r| {
                        r.passkey.is_none()
                            && r.username
                                .as_deref()
                                .is_some_and(|u| u.to_lowercase() == user)
                    })
            });
        let first = matches.next()?;
        matches.next().is_none().then_some(first)
    }

    /// The import dialog's primary button.
    pub fn confirm_import(&mut self) {
        let Some(ModalState::ImportPasskeys(preview)) = self.modal.take() else {
            return;
        };
        let items: Vec<PlannedImport> = preview
            .items
            .into_iter()
            .filter(|i| i.duplicate_of.is_none())
            .collect();
        if items.is_empty() {
            return self.set_toast("Nothing new to import", false);
        }
        self.passkey_job = Some("Importing passkeys…");
        self.request_decrypt(WorkerRequest::ImportPasskeys(items));
    }

    /// Every entry known to hold a passkey: indexed ones, and everything under `passkeys/`.
    pub fn passkey_paths(&self) -> Vec<String> {
        let index = self
            .store_dir
            .as_deref()
            .and_then(|d| self.site_index.store(d));
        let folder = format!("{PASSKEY_FOLDER}/");
        self.entries
            .iter()
            .filter(|e| {
                e.path.starts_with(&folder)
                    || index
                        .and_then(|i| i.entries.get(&e.path))
                        .is_some_and(|r| r.passkey.is_some())
            })
            .map(|e| e.path.clone())
            .collect()
    }

    /// Writes the passkeys of `paths` to `dest`, unencrypted: a KeePassXC `.passkey` file for
    /// one passkey, a CXF file otherwise.
    pub fn export_passkeys(&mut self, dest: PathBuf, paths: Vec<String>) {
        self.modal = None;
        if paths.is_empty() {
            return self.set_toast("passGUI knows of no passkeys to export", true);
        }
        self.passkey_job = Some("Exporting passkeys…");
        self.request_decrypt(WorkerRequest::ExportPasskeys {
            paths,
            dest,
            account_seed: self.store_dir_display.clone(),
        });
    }

    /// Settings → Passkeys → Rebuild index: decrypts every entry once, to find passkeys and
    /// sites that arrived from elsewhere (`pass git pull`, another computer).
    pub fn rebuild_site_index(&mut self) {
        if self.store_dir.is_none() || self.passkey_job.is_some() {
            return;
        }
        self.passkey_job = Some("Reading every entry…");
        let paths = self.entries.iter().map(|e| e.path.clone()).collect();
        self.request_decrypt(WorkerRequest::RebuildIndex { paths });
    }

    pub fn finish_import(&mut self, report: ImportReport) {
        self.passkey_job = None;
        let ImportReport {
            index,
            saved,
            skipped,
        } = report;
        self.update_site_index(|idx| idx.entries.extend(index.entries));
        if !saved.is_empty() {
            self.request(WorkerRequest::RefreshVault);
        }
        let mut message = format!("Imported {}", plural(saved.len(), "passkey", "passkeys"));
        if let Some(first) = skipped.first() {
            message += &format!(
                "; skipped {} ({}: {})",
                skipped.len(),
                first.what,
                first.why
            );
        }
        self.set_toast(message, saved.is_empty() && !skipped.is_empty());
    }

    pub fn finish_export(&mut self, report: ExportReport) {
        self.passkey_job = None;
        let name = report.dest.file_name().map_or_else(
            || report.dest.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        match report.result {
            Ok(n) => {
                let mut message = format!(
                    "Exported {} to {name}, unencrypted: delete it once it's imported",
                    plural(n, "passkey", "passkeys")
                );
                if !report.skipped.is_empty() {
                    message += &format!("; {} couldn't be read", report.skipped.len());
                }
                self.set_toast(message, false);
            }
            Err(e) => self.set_toast(format!("Export failed: {e}"), true),
        }
    }

    pub fn finish_rebuild(&mut self, report: RebuildReport) {
        self.passkey_job = None;
        let RebuildReport {
            mut index,
            read,
            failed,
        } = report;
        let passkeys = index
            .entries
            .values()
            .filter(|r| r.passkey.is_some())
            .count();
        self.update_site_index(|idx| {
            for path in &read {
                match index.entries.remove(path) {
                    Some(record) => {
                        idx.entries.insert(path.clone(), record);
                    }
                    None => idx.forget(path),
                }
            }
        });
        let mut message = format!(
            "Index rebuilt: {} read, {} found",
            plural(read.len(), "entry", "entries"),
            plural(passkeys, "passkey", "passkeys")
        );
        if !failed.is_empty() {
            message += &format!("; {} couldn't be decrypted", failed.len());
        }
        self.set_toast(message, !failed.is_empty());
    }
}

// --- On the vault worker ------------------------------------------------------------------------

fn file_exists(backend: &PassBackend, path: &str) -> bool {
    backend.store_dir().join(format!("{path}.gpg")).exists()
}

/// The credential ID of the passkey `path` holds, decrypting it once.
fn credential_of(
    backend: &PassBackend,
    cache: &mut HashMap<String, Option<String>>,
    path: &str,
) -> Option<String> {
    cache
        .entry(path.to_owned())
        .or_insert_with(|| {
            backend.show(path).ok().and_then(|raw| {
                ParsedEntry::parse(&raw)
                    .passkey
                    .as_ref()
                    .map(|p| p.credential_id.clone())
            })
        })
        .clone()
}

pub fn import(backend: &PassBackend, items: Vec<PlannedImport>) -> WorkerResponse {
    let mut report = ImportReport::default();
    let mut held: HashMap<String, Option<String>> = HashMap::new();
    let mut written: HashSet<String> = HashSet::new();
    for item in items {
        let what = describe(&item.found);
        let skip = |why: String| Skipped {
            what: what.clone(),
            why,
        };
        let id = item.found.passkey.credential_id.clone();
        if let Some(path) = item
            .check
            .iter()
            .find(|path| credential_of(backend, &mut held, path).as_deref() == Some(id.as_str()))
        {
            report
                .skipped
                .push(skip(format!("already in passGUI as {path}")));
            continue;
        }
        let attached = match &item.target {
            ImportTarget::Attach(path) => match backend.show(path) {
                Ok(raw) => {
                    let entry = ParsedEntry::parse(&raw);
                    match &entry.passkey {
                        Some(p) if p.credential_id == id => {
                            report
                                .skipped
                                .push(skip(format!("already in passGUI as {path}")));
                            continue;
                        }
                        // The login got a passkey of its own since it was indexed.
                        Some(_) => None,
                        None => Some((path.clone(), entry)),
                    }
                }
                Err(e) => {
                    report
                        .skipped
                        .push(skip(format!("{path} couldn't be decrypted: {e}")));
                    continue;
                }
            },
            ImportTarget::NewEntry(_) => None,
        };
        let (path, mut entry) = attached.unwrap_or_else(|| {
            let p = &item.found.passkey;
            let path = unique_passkey_path(&p.rp_id, p.user_name.as_deref(), |c| {
                file_exists(backend, c) || written.contains(c)
            });
            let mut entry = ParsedEntry::parse("");
            entry.urls.extend(item.found.url.clone());
            (path, entry)
        });
        entry.passkey = Some(item.found.passkey.clone());
        match backend.insert_multiline(&path, &entry.serialize(), true) {
            Ok(()) => {
                report.index.record(
                    &path,
                    crate::browser::work::modified_unix(backend, &path),
                    &entry,
                );
                written.insert(path.clone());
                report.saved.push(path);
            }
            Err(e) => report.skipped.push(skip(format!("couldn't be saved: {e}"))),
        }
    }
    WorkerResponse::PasskeysImported(report)
}

/// Writes `bytes` to `dest` readable by the user only, replacing what's there.
fn write_private(dest: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(dest)
        .map_err(|e| e.to_string())?;
    // A file that was already there keeps its old mode otherwise.
    file.set_permissions(std::fs::Permissions::from_mode(0o600))
        .map_err(|e| e.to_string())?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|e| e.to_string())
}

pub fn export(
    backend: &PassBackend,
    paths: Vec<String>,
    dest: PathBuf,
    account_seed: &str,
) -> WorkerResponse {
    let mut skipped = Vec::new();
    let mut entries: Vec<(String, ParsedEntry)> = Vec::new();
    for path in paths {
        match backend.show(&path) {
            Ok(raw) => {
                let entry = ParsedEntry::parse(&raw);
                if entry.passkey.is_some() {
                    entries.push((path, entry));
                }
            }
            Err(why) => skipped.push(Skipped { what: path, why }),
        }
    }
    let single = dest
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("passkey"));
    let content = match entries.as_slice() {
        [] => Err("No passkeys to export.".to_owned()),
        [(_, entry)] if single => {
            let p = entry.passkey.as_ref().expect("filtered above");
            exchange::write_keepassxc(p, entry.urls.first().map(String::as_str))
        }
        _ if single => {
            Err("A .passkey file holds one passkey; save several as a .json file.".to_owned())
        }
        all => {
            let pairs: Vec<(String, &crate::pass_format::PasskeyFields)> = all
                .iter()
                .map(|(path, e)| (path.clone(), e.passkey.as_ref().expect("filtered above")))
                .collect();
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            Ok(exchange::write_cxf(&pairs, account_seed, now))
        }
    };
    let result = content
        .and_then(|c| write_private(&dest, c.as_bytes()))
        .map(|()| entries.len());
    WorkerResponse::PasskeysExported(ExportReport {
        dest,
        result,
        skipped,
    })
}

pub fn rebuild_index(backend: &PassBackend, paths: Vec<String>) -> WorkerResponse {
    let mut index = StoreIndex::default();
    let mut read = Vec::new();
    let mut failed = Vec::new();
    for path in paths {
        match backend.show(&path) {
            Ok(raw) => {
                let modified = crate::browser::work::modified_unix(backend, &path);
                index.record(&path, modified, &ParsedEntry::parse(&raw));
                read.push(path);
            }
            Err(_) => failed.push(path),
        }
    }
    WorkerResponse::IndexRebuilt(RebuildReport {
        index,
        read,
        failed,
    })
}
