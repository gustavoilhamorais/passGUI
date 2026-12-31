//! The Orkestia Vault: an organization's secrets, on a screen of their own next to the pass store.
//!
//! It isn't a second pass store. Values are sealed: passGUI writes them and never reads one back,
//! and what matters about a secret is who may use it, where it may be sent and what has happened
//! to it. So passGUI lists the paths an API key can see (metadata only), shows a secret's access
//! rules, destinations, activity and versions, writes new versions with check-and-set, changes
//! access after a review, and deletes paths after a confirmation.
//!
//! The window keeps all of this apart from the pass store's state ([`state::OrkestiaState`]), so
//! the browser extension, the tray and the lock screen keep working on pass meanwhile.

pub mod access;
pub mod client;
pub mod keyring;
pub mod state;
pub mod workflows;

pub use client::{
    ApiKey, AuditEvent, Client, Connection, Identity, SecretDetail, SecretSummary, SecretValue,
    SecretWrite, VaultError,
};
pub use keyring::KeyStore;
use serde_json::Value;
pub use workflows::SavedWorkflow;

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
    Open(Connection),
    /// Delete this vault's key from the keyring.
    Forget(Connection),
    /// List the open vault again.
    List,
    /// The organization's saved workflows, which rules can name.
    Workflows,
    /// A secret's metadata, rules, binding and versions.
    Load {
        path: String,
    },
    /// A secret's audit events.
    Activity {
        path: String,
    },
    /// A new secret (check-and-set 0) or a new version over the one that was opened.
    Write(SecretWrite),
    Delete {
        path: String,
    },
    SetAccess(Box<AccessChange>),
}

/// A reviewed change of a secret's access rules and usage binding.
#[derive(Debug)]
pub struct AccessChange {
    pub path: String,
    /// The rules and binding the change was reviewed against.
    pub seen_rules: Vec<Value>,
    pub seen_usage: Option<Value>,
    /// What to write; `None` leaves it.
    pub rules: Option<Vec<Value>>,
    /// `Value::Null` removes the binding.
    pub usage: Option<Value>,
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

#[derive(Debug)]
pub enum VaultResponse {
    Tested(Result<VaultReport, VaultError>),
    Connected(Result<VaultReport, VaultError>),
    /// [`VaultRequest::Open`]: the vault, listed.
    Opened {
        conn: Connection,
        result: Result<(Identity, Vec<SecretSummary>), VaultError>,
    },
    Forgotten(Result<(), String>),
    Listed(Result<Vec<SecretSummary>, VaultError>),
    Workflows(Result<Vec<SavedWorkflow>, VaultError>),
    Loaded {
        path: String,
        result: Result<Box<SecretDetail>, VaultError>,
    },
    Activity {
        path: String,
        result: Result<Vec<AuditEvent>, VaultError>,
    },
    Written {
        path: String,
        cas: u64,
        result: Result<u64, VaultError>,
        /// After a conflict: the secret as it is now.
        latest: Option<Box<SecretDetail>>,
    },
    Deleted {
        path: String,
        result: Result<(), VaultError>,
    },
    AccessSet {
        path: String,
        result: Result<(), VaultError>,
        /// The secret as it is after the call, whatever happened.
        latest: Option<Box<SecretDetail>>,
    },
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

/// Writes the reviewed change, if access is still what it was reviewed against. The binding goes
/// first: if the rules then fail to write, nobody new was let in, and only the destinations
/// changed, as reviewed.
fn set_access(client: &mut Client, change: &AccessChange) -> Result<(), VaultError> {
    let now = client.metadata(&change.path)?;
    if now.rules != change.seen_rules || now.usage != change.seen_usage {
        return Err(VaultError::AccessChanged);
    }
    if let Some(usage) = &change.usage {
        client.set_usage(&change.path, usage)?;
    }
    if let Some(rules) = &change.rules {
        client.set_rules(&change.path, rules)?;
    }
    Ok(())
}

/// The vault worker's side of [`VaultRequest`]. `open`: the vault being worked on.
pub fn handle_vault(
    keys: &KeyStore,
    open: &mut Option<Client>,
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
        VaultRequest::Open(conn) => {
            *open = None;
            let result = client_for(keys, &conn, None).and_then(|mut c| {
                let server = c.initialize()?;
                let mut identity = c.whoami()?;
                identity.server = server;
                if !client::same_org(&c.connection().organization, &identity.organization) {
                    return Err(VaultError::WrongOrganization);
                }
                let secrets = c.list()?;
                *open = Some(c);
                Ok((identity, secrets))
            });
            VaultResponse::Opened { conn, result }
        }
        VaultRequest::Forget(conn) => {
            *open = None;
            VaultResponse::Forgotten(keys.delete(&conn.normalized().account()))
        }
        VaultRequest::List => VaultResponse::Listed(on(open, Client::list)),
        VaultRequest::Workflows => VaultResponse::Workflows(on(open, Client::saved_workflows)),
        VaultRequest::Load { path } => {
            let result = on(open, |c| c.metadata(&path).map(Box::new));
            VaultResponse::Loaded { path, result }
        }
        VaultRequest::Activity { path } => {
            let result = on(open, |c| c.activity(&path));
            VaultResponse::Activity { path, result }
        }
        VaultRequest::Write(write) => {
            let result = on(open, |c| c.write(&write));
            let latest = (result == Err(VaultError::Conflict))
                .then(|| on(open, |c| c.metadata(&write.path)).ok())
                .flatten()
                .map(Box::new);
            VaultResponse::Written {
                cas: write.cas,
                path: write.path,
                result,
                latest,
            }
        }
        VaultRequest::Delete { path } => {
            let result = on(open, |c| c.delete(&path).map(drop));
            VaultResponse::Deleted { path, result }
        }
        VaultRequest::SetAccess(change) => {
            let result = on(open, |c| set_access(c, &change));
            let latest = on(open, |c| c.metadata(&change.path)).ok().map(Box::new);
            VaultResponse::AccessSet {
                path: change.path,
                result,
                latest,
            }
        }
    }
}

/// Runs `f` on the open vault.
fn on<T>(
    open: &mut Option<Client>,
    f: impl FnOnce(&mut Client) -> Result<T, VaultError>,
) -> Result<T, VaultError> {
    f(open.as_mut().ok_or(VaultError::NotConnected)?)
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn requests_need_an_open_vault() {
        let keys = KeyStore::memory();
        let mut open = None;
        let resp = handle_vault(&keys, &mut open, VaultRequest::List);
        assert!(matches!(
            resp,
            VaultResponse::Listed(Err(VaultError::NotConnected))
        ));
    }
}
