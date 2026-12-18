//! The Orkestia Vault as a passGUI vault, next to the pass store ([`crate::vault::PassBackend`]).
//!
//! passGUI lists the paths an Orkestia API key can see (metadata only), opens one on selection
//! (its metadata and versions, and its value where the vault releases it), writes new versions
//! with check-and-set, and deletes paths after a confirmation. Folders are the paths' segments.
//!
//! The vault keeps values sealed from API keys by default (`vault.secret.read` isn't exposed for
//! direct calls): workflows and agents use them by reference. passGUI then shows everything but
//! the value, and writing a new version still works.

pub mod client;
pub mod keyring;
pub mod state;

use crate::pass_format::ParsedEntry;
use crate::vault::{GitStatus, VaultEntryMeta};
use crate::worker::{WorkerRequest, WorkerResponse};
pub use client::{
    ApiKey, Client, Connection, Identity, SecretDetail, SecretSummary, SecretValue, SecretWrite,
    VaultError,
};
pub use keyring::KeyStore;
use std::collections::HashMap;
use std::fmt;

#[derive(Debug)]
pub enum VaultRequest {
    /// Check a connection: the server, who the key signs in as, and what it can see. `key`:
    /// the one typed, else the one in the keyring.
    Test {
        conn: Connection,
        key: Option<ApiKey>,
    },
    /// Test, then save the typed key in the keyring.
    Connect {
        conn: Connection,
        key: Option<ApiKey>,
    },
    /// Work on this vault from now on (its key from the keyring), and list it.
    Use(Connection),
    /// Delete this vault's key from the keyring.
    Forget(Connection),
}

/// What a connection test found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VaultReport {
    pub identity: Identity,
    /// The connection, with the key's organization filled in.
    pub conn: Connection,
    /// Paths the key can see under the prefix.
    pub secrets: usize,
    /// The key is (now) in the keyring.
    pub key_saved: bool,
}

/// A secret opened on selection: its metadata, and its value where the vault released it.
pub struct OpenedSecret {
    pub path: String,
    pub detail: SecretDetail,
    pub value: Option<Box<ParsedEntry>>,
    /// The vault keeps the value from this key.
    pub sealed: bool,
}

impl fmt::Debug for OpenedSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenedSecret")
            .field("path", &self.path)
            .field("sealed", &self.sealed)
            .field("value", &self.value.as_ref().map(|_| ".."))
            .finish()
    }
}

#[derive(Debug)]
pub enum VaultResponse {
    Tested(Result<VaultReport, VaultError>),
    Connected(Result<VaultReport, VaultError>),
    /// [`VaultRequest::Use`]: the vault, listed.
    Opened {
        conn: Connection,
        result: Result<(Identity, Vec<VaultEntryMeta>), VaultError>,
    },
    Entry {
        path: String,
        result: Result<Box<OpenedSecret>, VaultError>,
    },
    Forgotten(Result<(), String>),
}

/// What a write keeps of the version it replaces: check-and-set on it, same description and
/// labels.
#[derive(Clone, Debug, Default)]
struct Seen {
    version: u64,
    description: String,
    labels: Vec<(String, String)>,
}

/// The open Orkestia Vault, on the vault worker.
pub struct VaultBackend {
    client: Client,
    /// The versions and metadata last seen, for check-and-set writes.
    seen: HashMap<String, Seen>,
    /// The vault refused to release a value once: it won't for this key.
    sealed: bool,
}

impl VaultBackend {
    pub fn new(client: Client) -> Self {
        Self {
            client,
            seen: HashMap::new(),
            sealed: false,
        }
    }

    pub fn connection(&self) -> &Connection {
        self.client.connection()
    }

    pub fn list_entries(&mut self) -> Result<Vec<VaultEntryMeta>, VaultError> {
        let list = self.client.list()?;
        for s in &list {
            let seen = self.seen.entry(s.path.clone()).or_default();
            seen.version = s.version;
            seen.description = s.description.clone();
        }
        Ok(list.iter().map(SecretSummary::to_entry).collect())
    }

    /// The secret's metadata, and its value unless the vault keeps it sealed.
    pub fn open(&mut self, path: &str) -> Result<OpenedSecret, VaultError> {
        let detail = self.client.metadata(path)?;
        self.seen.insert(
            detail.path.clone(),
            Seen {
                version: detail.version,
                description: detail.description.clone(),
                labels: detail.labels.clone(),
            },
        );
        let value = if self.sealed {
            None
        } else {
            match self.client.reveal(&detail.path) {
                Ok(v) => Some(Box::new(ParsedEntry::parse(v.as_str()))),
                Err(VaultError::Sealed) => {
                    self.sealed = true;
                    None
                }
                Err(e) => return Err(e),
            }
        };
        Ok(OpenedSecret {
            path: detail.path.clone(),
            sealed: value.is_none(),
            detail,
            value,
        })
    }

    /// `pass insert`'s counterpart: a new secret (`overwrite` false, check-and-set 0) or a new
    /// version over the one last seen.
    pub fn save(&mut self, path: &str, content: &str, overwrite: bool) -> Result<u64, VaultError> {
        let path = client::clean_path(path).ok_or(VaultError::Refused("INVALID_PATH".into()))?;
        let base = if overwrite {
            match self.seen.get(&path) {
                // Labels come with the metadata: a path only listed hasn't got them yet.
                Some(seen) if seen.version > 0 && !seen.labels.is_empty() => seen.clone(),
                _ => match self.client.metadata(&path) {
                    Ok(d) => Seen {
                        version: d.version,
                        description: d.description,
                        labels: d.labels,
                    },
                    Err(VaultError::NotFound) => Seen::default(),
                    Err(e) => return Err(e),
                },
            }
        } else {
            Seen::default()
        };
        let Seen {
            version: cas,
            description,
            labels,
        } = base;
        let description = if description.is_empty() {
            "Saved with passGUI".to_owned()
        } else {
            description
        };
        let version = self.client.write(&SecretWrite {
            path: path.clone(),
            value: SecretValue::new(secret_text(content)),
            cas,
            description,
            labels,
        })?;
        if let Some(seen) = self.seen.get_mut(&path) {
            seen.version = version;
        }
        Ok(version)
    }

    pub fn remove(&mut self, path: &str) -> Result<(), VaultError> {
        self.client.delete(path)?;
        self.seen.remove(path);
        Ok(())
    }

    /// The first line of the value, for a quick copy.
    fn password(&mut self, path: &str) -> Result<zeroize::Zeroizing<String>, VaultError> {
        if self.sealed {
            return Err(VaultError::Sealed);
        }
        let value = self.client.reveal(path).inspect_err(|e| {
            if *e == VaultError::Sealed {
                self.sealed = true;
            }
        })?;
        let first = value.as_str().lines().next().unwrap_or_default();
        Ok(zeroize::Zeroizing::new(first.to_owned()))
    }

    /// Runs `req` if it's one the vault answers, or hands it back for the pass store.
    pub fn handle(&mut self, req: WorkerRequest) -> Result<WorkerResponse, Box<WorkerRequest>> {
        Ok(match req {
            WorkerRequest::RefreshVault => WorkerResponse::VaultRefreshed {
                entries: self.list_entries().map_err(|e| e.to_string()),
                git: GitStatus::default(),
            },
            WorkerRequest::DecryptEntry { path } => {
                let result = self.open(&path).map(Box::new);
                WorkerResponse::Vault(VaultResponse::Entry { path, result })
            }
            WorkerRequest::QuickCopyPassword { path } => WorkerResponse::QuickCopyReady {
                secret: self.password(&path).map_err(|e| e.to_string()),
                path,
            },
            WorkerRequest::SaveEntry {
                path,
                content,
                force,
            } => WorkerResponse::EntrySaved {
                result: self
                    .save(&path, &content, force)
                    .map(|_| ())
                    .map_err(|e| match e {
                        VaultError::Conflict if !force => {
                            "A secret already exists at that path.".to_owned()
                        }
                        e => e.to_string(),
                    }),
                path,
            },
            WorkerRequest::DeleteEntry { path } => WorkerResponse::EntryDeleted {
                result: self.remove(&path).map_err(|e| e.to_string()),
                path,
            },
            WorkerRequest::RenameEntry { old_path, new_path } => WorkerResponse::EntryRenamed {
                old_path,
                new_path,
                result: Err(NO_MOVE.to_owned()),
            },
            WorkerRequest::DuplicateEntry { dst_path, .. } => WorkerResponse::EntryDuplicated {
                dst_path,
                result: Err(NO_MOVE.to_owned()),
            },
            WorkerRequest::DeepSearch { query } => WorkerResponse::DeepSearchDone {
                query,
                result: Err(
                    "Deep search reads every value; the Orkestia Vault keeps them sealed."
                        .to_owned(),
                ),
            },
            WorkerRequest::GitPull | WorkerRequest::GitPush => WorkerResponse::GitSyncDone {
                op: "sync",
                result: Err("The Orkestia Vault keeps its own history (versions).".to_owned()),
                git: GitStatus::default(),
            },
            // Nothing of the vault is cached on this side: the app wipes what it opened.
            WorkerRequest::LockGpgAgent => WorkerResponse::GpgLocked { result: Ok(()) },
            WorkerRequest::CheckUnlock => WorkerResponse::UnlockChecked(Default::default()),
            WorkerRequest::Guarded { request, .. } => return self.handle(*request),
            other => return Err(Box::new(other)),
        })
    }
}

const NO_MOVE: &str = "The Orkestia Vault can't move or copy a sealed secret: write it at the new \
                       path, then delete the old one.";

/// A one-line value is stored without the newline pass ends it with, so an API token written
/// from passGUI is exactly the token for the workflows that use it.
fn secret_text(content: &str) -> &str {
    match content.strip_suffix('\n') {
        Some(line) if !line.contains('\n') => line,
        _ => content,
    }
}

/// Connects with `key`, or the keyring's key for `conn`.
fn client_for(
    keys: &KeyStore,
    conn: &Connection,
    key: Option<ApiKey>,
) -> Result<Client, VaultError> {
    let conn = conn.clone().normalized();
    client::check_url(&conn.url)?;
    let key = match key.filter(|k| !k.is_empty()) {
        Some(k) => k,
        None if conn.organization.is_empty() => return Err(VaultError::NoKey),
        None => keys
            .load(&conn.account())
            .map_err(VaultError::Keyring)?
            .ok_or(VaultError::NoKey)?,
    };
    Client::new(conn, key)
}

/// initialize, whoami (the organization), and a listing.
fn test(client: &mut Client) -> Result<VaultReport, VaultError> {
    let server = client.initialize()?;
    let mut identity = client.whoami()?;
    identity.server = server;
    let typed = client.connection().organization.clone();
    if !typed.is_empty() && !client::same_org(&typed, &identity.organization) {
        return Err(VaultError::WrongOrganization);
    }
    client.set_organization(&identity.organization);
    let secrets = client.list()?.len();
    Ok(VaultReport {
        identity,
        conn: client.connection().clone(),
        secrets,
        key_saved: false,
    })
}

/// The vault worker's side of [`VaultRequest`].
pub fn handle_vault(
    keys: &KeyStore,
    open: &mut Option<VaultBackend>,
    req: VaultRequest,
) -> VaultResponse {
    match req {
        VaultRequest::Test { conn, key } => {
            VaultResponse::Tested(client_for(keys, &conn, key).and_then(|mut c| test(&mut c)))
        }
        VaultRequest::Connect { conn, key } => {
            let typed = key.as_ref().is_some_and(|k| !k.is_empty());
            let result = client_for(keys, &conn, key).and_then(|mut c| {
                let mut report = test(&mut c)?;
                if typed {
                    keys.save(&report.conn.account(), c.key())
                        .map_err(VaultError::Keyring)?;
                }
                report.key_saved = true;
                Ok(report)
            });
            VaultResponse::Connected(result)
        }
        VaultRequest::Use(conn) => {
            *open = None;
            let result = client_for(keys, &conn, None).and_then(|mut c| {
                let server = c.initialize()?;
                let mut identity = c.whoami()?;
                identity.server = server;
                if !client::same_org(&c.connection().organization, &identity.organization) {
                    return Err(VaultError::WrongOrganization);
                }
                let mut backend = VaultBackend::new(c);
                let entries = backend.list_entries()?;
                *open = Some(backend);
                Ok((identity, entries))
            });
            VaultResponse::Opened { conn, result }
        }
        VaultRequest::Forget(conn) => {
            *open = None;
            VaultResponse::Forgotten(keys.delete(&conn.normalized().account()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_line_values_lose_the_trailing_newline() {
        assert_eq!(secret_text("tok_123\n"), "tok_123");
        assert_eq!(secret_text("tok_123"), "tok_123");
        assert_eq!(
            secret_text("pw\nlogin: alice\n"),
            "pw\nlogin: alice\n",
            "a multi-line entry keeps pass's format"
        );
    }

    #[test]
    fn a_key_is_needed_to_connect() {
        let keys = KeyStore::memory();
        let conn = Connection::default();
        assert!(matches!(
            client_for(&keys, &conn, None),
            Err(VaultError::NoKey)
        ));
        let conn = Connection {
            organization: "0f1e2d3c4b5a69788796a5b4c3d2e1f0".into(),
            ..Connection::default()
        };
        assert!(matches!(
            client_for(&keys, &conn, None),
            Err(VaultError::NoKey)
        ));
        keys.save(&conn.account(), &ApiKey::new("ork-test"))
            .unwrap();
        assert!(client_for(&keys, &conn, None).is_ok());
        let plain = Connection {
            url: "http://vault.example.org/mcp".into(),
            ..conn
        };
        assert!(matches!(
            client_for(&keys, &plain, Some(ApiKey::new("k"))),
            Err(VaultError::InvalidUrl(_))
        ));
    }
}
