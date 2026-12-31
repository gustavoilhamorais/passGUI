//! A small MCP client for the Orkestia Vault: JSON-RPC over HTTPS to the Orkestia MCP server,
//! answered as JSON or as a server-sent event stream. The vault is a set of workflows
//! (`vault.secret.list`, `.metadata.get`, `.write`, `.metadata.delete`, `.rules.set`,
//! `.usage.set` and `vault.audit.list`) started with the `start_workflow` tool. None of them
//! returns a value: passGUI writes values and never reads one back.
//!
//! The API key goes only in the `Authorization` header of requests to the configured server, over
//! TLS (rustls with the Mozilla roots, preferring the post-quantum hybrid X25519MLKEM768 key
//! exchange; plain HTTP is allowed only to this computer, for tests).
//! Redirects aren't followed, so the key never travels anywhere else. Nothing here logs, and errors
//! are fixed sentences or the vault's own error codes, never server text that could echo a request.
//! Every answer is parsed into JSON whose strings are zeroed on drop ([`Answer`]).

use super::workflows::SavedWorkflow;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};
use zeroize::{Zeroize, Zeroizing};

pub const DEFAULT_URL: &str = "https://mcp.orkestia.dev/mcp";
pub const DEFAULT_MOUNT: &str = "kv";
/// `vault.secret.list` returns at most this many paths.
pub const MAX_LIST: usize = 500;
/// How long one call may take, end to end.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(30);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// The largest answer read.
const MAX_BODY: u64 = 4 * 1024 * 1024;
const PROTOCOL_VERSION: &str = "2025-03-26";
/// How many audit events of a secret are shown.
pub const ACTIVITY_LIMIT: usize = 20;
/// Saved workflows are read this many at a time, and at most this many times over.
const WORKFLOW_PAGE: usize = 200;
const WORKFLOW_PAGES: usize = 5;

/// Where the vault is. The API key isn't here: it lives in the keyring ([`super::keyring`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Connection {
    /// The MCP endpoint.
    pub url: String,
    /// The organization's uuid; empty takes the API key's.
    pub organization: String,
    /// The secrets engine mount.
    pub mount: String,
    /// Only paths under this prefix (empty: the whole mount).
    pub prefix: String,
}

impl Default for Connection {
    fn default() -> Self {
        Self {
            url: DEFAULT_URL.to_owned(),
            organization: String::new(),
            mount: DEFAULT_MOUNT.to_owned(),
            prefix: String::new(),
        }
    }
}

impl Connection {
    /// Trimmed fields, the default mount when none was typed, and a prefix without slashes at
    /// either end.
    pub fn normalized(mut self) -> Self {
        self.url = self.url.trim().to_owned();
        self.organization = self.organization.trim().to_owned();
        self.mount = self.mount.trim().trim_matches('/').to_owned();
        if self.mount.is_empty() {
            self.mount = DEFAULT_MOUNT.to_owned();
        }
        self.prefix = self.prefix.trim().trim_matches('/').to_owned();
        self
    }

    /// "kv on mcp.orkestia.dev".
    pub fn describe(&self) -> String {
        format!(
            "{} on {}",
            self.mount,
            host_of(&self.url).unwrap_or(self.url.as_str())
        )
    }

    /// The keyring account the API key is saved under: one per server and organization.
    pub fn account(&self) -> String {
        format!("{}#{}", self.url.trim(), org_key(&self.organization))
    }

    /// The URL is https (or http to this computer).
    pub fn is_tls(&self) -> bool {
        self.url.trim().to_ascii_lowercase().starts_with("https://")
    }
}

/// An organization uuid as the vault compares it: lower case, without dashes.
fn org_key(org: &str) -> String {
    org.trim()
        .chars()
        .filter(|c| *c != '-')
        .collect::<String>()
        .to_ascii_lowercase()
}

/// Whether two organization uuids name the same organization (with or without dashes).
pub fn same_org(a: &str, b: &str) -> bool {
    org_key(a) == org_key(b)
}

/// The API key: wiped on drop, never shown by `Debug`.
#[derive(Clone)]
pub struct ApiKey(Zeroizing<String>);

impl ApiKey {
    pub fn new(key: &str) -> Self {
        Self(Zeroizing::new(key.trim().to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ApiKey(..)")
    }
}

/// A secret's value: wiped on drop, never shown by `Debug`.
pub struct SecretValue(Zeroizing<String>);

impl SecretValue {
    pub fn new(value: &str) -> Self {
        Self(Zeroizing::new(value.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretValue(..)")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VaultError {
    /// The server address isn't one passGUI sends a key to.
    InvalidUrl(&'static str),
    /// No API key was typed and none is saved for this vault.
    NoKey,
    /// The keyring couldn't save, read or delete the key.
    Keyring(String),
    NotConnected,
    Unauthorized,
    Http(u16),
    Timeout,
    Tls,
    Network,
    /// The answer wasn't the MCP / JSON-RPC passGUI expects.
    Protocol,
    WrongOrganization,
    NotFound,
    /// Check-and-set: the secret changed since it was opened (or exists, for a new one).
    Conflict,
    AccessDenied,
    /// The access rules or destinations changed since the change to them was reviewed.
    AccessChanged,
    /// The vault's own reason for refusing access rules or destinations (they hold no value).
    Invalid(String),
    /// Another refusal, by its code (only `A-Z`, `0-9`, `_`, or a single word).
    Refused(String),
}

impl fmt::Display for VaultError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidUrl(why) => f.write_str(why),
            Self::NoKey => f.write_str("Paste the API key: none is saved for this vault."),
            Self::Keyring(why) => f.write_str(why),
            Self::NotConnected => f.write_str("Not connected to the Orkestia Vault."),
            Self::Unauthorized => f.write_str("The Orkestia Vault refused this API key."),
            Self::Http(code) => write!(f, "The Orkestia Vault answered HTTP {code}."),
            Self::Timeout => f.write_str("The Orkestia Vault didn't answer in time."),
            Self::Tls => f.write_str("Couldn't make a verified TLS connection to the server."),
            Self::Network => f.write_str("Couldn't reach the Orkestia Vault."),
            Self::Protocol => f.write_str("The server didn't answer like an Orkestia MCP server."),
            Self::WrongOrganization => f.write_str("This API key belongs to another organization."),
            Self::NotFound => f.write_str("That secret isn't in the vault."),
            Self::Conflict => f.write_str(
                "The secret changed in the vault since it was opened (or already exists).",
            ),
            Self::AccessDenied => f.write_str("This API key may not do that in the vault."),
            Self::AccessChanged => f.write_str(
                "Access to this secret changed in the vault. Check it and review your change again.",
            ),
            Self::Invalid(why) => write!(f, "The Orkestia Vault refused it: {why}"),
            Self::Refused(code) => write!(f, "The Orkestia Vault refused the request ({code})."),
        }
    }
}

/// Checks that `url` is one passGUI sends an API key to: https, or http to this computer.
pub fn check_url(url: &str) -> Result<(), VaultError> {
    let url = url.trim();
    let Some((scheme, rest)) = url.split_once("://") else {
        return Err(VaultError::InvalidUrl(
            "Type the server's address, like https://mcp.orkestia.dev/mcp.",
        ));
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.contains('@') {
        return Err(VaultError::InvalidUrl(
            "Leave the user name and password out of the address: the API key has its own field.",
        ));
    }
    if host_of_authority(authority).is_empty() {
        return Err(VaultError::InvalidUrl("The address has no host."));
    }
    match scheme.to_ascii_lowercase().as_str() {
        "https" => Ok(()),
        "http" if is_loopback(host_of_authority(authority)) => Ok(()),
        "http" => Err(VaultError::InvalidUrl(
            "Use https://: passGUI sends the API key over TLS only.",
        )),
        _ => Err(VaultError::InvalidUrl(
            "The address must start with https://.",
        )),
    }
}

/// The host of `url`, without port or brackets.
pub fn host_of(url: &str) -> Option<&str> {
    let rest = url.trim().split_once("://")?.1;
    let host = host_of_authority(rest.split(['/', '?', '#']).next()?);
    (!host.is_empty()).then_some(host)
}

fn host_of_authority(authority: &str) -> &str {
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    if let Some(v6) = authority.strip_prefix('[') {
        return v6.split(']').next().unwrap_or("");
    }
    authority.split(':').next().unwrap_or("")
}

fn is_loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// A path as the vault takes it: slash-separated, no empty segments, no `.` or `..`.
pub fn clean_path(path: &str) -> Option<String> {
    let path = path.trim().trim_matches('/');
    let ok = !path.is_empty()
        && path
            .split('/')
            .all(|seg| !seg.trim().is_empty() && seg != "." && seg != "..");
    ok.then(|| path.to_owned())
}

/// Who the API key signs in as.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Identity {
    pub organization: String,
    pub organization_name: String,
    /// The key's e-mail, or its user name.
    pub user: String,
    /// The MCP server's name and version.
    pub server: String,
}

/// A path in `vault.secret.list`: metadata only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecretSummary {
    pub path: String,
    pub version: u64,
    pub description: String,
    pub updated_unix: u64,
}

impl SecretSummary {
    /// The entry the list and folder tree show for it.
    pub fn to_entry(&self) -> crate::vault::VaultEntryMeta {
        let (folder, name) = match self.path.rsplit_once('/') {
            Some((f, n)) => (f.to_owned(), n.to_owned()),
            None => (String::new(), self.path.clone()),
        };
        crate::vault::VaultEntryMeta {
            path: self.path.clone(),
            name,
            folder,
            modified_unix: self.updated_unix,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionInfo {
    pub version: u64,
    pub state: String,
    pub created_at: String,
    pub created_by: String,
}

/// `vault.secret.metadata.get`: everything about a secret but its value.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SecretDetail {
    pub path: String,
    pub version: u64,
    pub max_versions: u64,
    pub description: String,
    /// `custom_metadata`, which the vault stores unencrypted.
    pub labels: Vec<(String, String)>,
    /// Oldest first.
    pub versions: Vec<VersionInfo>,
    pub created_by: String,
    pub updated_by: String,
    /// The access rules, as the vault stored them ([`super::access::Rule`] reads one). None:
    /// nobody may use the value.
    pub rules: Vec<Value>,
    /// The binding `vault.http.request` follows, as stored ([`super::access::Usage`]).
    pub usage: Option<Value>,
}

impl SecretDetail {
    pub fn label(&self, key: &str) -> Option<&str> {
        self.labels
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// The versions not deleted or destroyed.
    pub fn live_versions(&self) -> usize {
        self.versions.iter().filter(|v| v.state == "active").count()
    }

    pub fn parsed_rules(&self) -> Vec<super::access::Rule> {
        self.rules.iter().map(super::access::Rule::parse).collect()
    }

    pub fn binding(&self) -> Option<super::access::Usage> {
        self.usage.as_ref().map(super::access::Usage::parse)
    }

    /// The current version, if the history lists it.
    pub fn current(&self) -> Option<&VersionInfo> {
        self.versions.iter().find(|v| v.version == self.version)
    }
}

/// One line of the vault's audit log (`vault.audit.list`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AuditEvent {
    pub at: String,
    /// `secret.use`, `secret.write`, `secret.rules.set`, …
    pub operation: String,
    /// `allowed`, `denied` or `error`.
    pub outcome: String,
    pub principal_kind: String,
    pub principal_ref: String,
    /// The vault's own explanation (`rule: no_rules`).
    pub reason: String,
    pub workflow_type: String,
    pub version: Option<u64>,
}

/// A new version (or a new secret) for `vault.secret.write`.
#[derive(Debug)]
pub struct SecretWrite {
    pub path: String,
    pub value: SecretValue,
    /// Check-and-set: 0 only creates; N writes only over version N.
    pub cas: u64,
    pub description: String,
    pub labels: Vec<(String, String)>,
}

/// A JSON answer whose strings are zeroed when it's dropped: one of them may be a secret.
struct Answer(Value);

impl Drop for Answer {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

fn wipe(v: &mut Value) {
    match v {
        Value::String(s) => s.zeroize(),
        Value::Array(items) => items.iter_mut().for_each(wipe),
        Value::Object(map) => map.values_mut().for_each(wipe),
        _ => {}
    }
}

pub struct Client {
    conn: Connection,
    key: ApiKey,
    agent: ureq::Agent,
    timeout: Duration,
    next_id: u64,
    /// `Mcp-Session-Id`, when the server hands one out.
    session: Option<String>,
    /// The protocol version `initialize` agreed on.
    protocol: Option<String>,
}

impl Client {
    pub fn new(conn: Connection, key: ApiKey) -> Result<Self, VaultError> {
        Self::with_timeout(conn, key, CALL_TIMEOUT)
    }

    pub fn with_timeout(
        conn: Connection,
        key: ApiKey,
        timeout: Duration,
    ) -> Result<Self, VaultError> {
        let conn = conn.normalized();
        check_url(&conn.url)?;
        if key.is_empty() {
            return Err(VaultError::NoKey);
        }
        let loopback = host_of(&conn.url).is_some_and(is_loopback);
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::Rustls)
            .root_certs(ureq::tls::RootCerts::WebPki)
            .unversioned_rustls_crypto_provider(Arc::new(
                rustls::crypto::aws_lc_rs::default_provider(),
            ))
            .build();
        let mut config = ureq::Agent::config_builder()
            .tls_config(tls)
            .https_only(!loopback)
            // The key must never follow a redirect to another server.
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_connect(Some(CONNECT_TIMEOUT.min(timeout)))
            .timeout_global(Some(timeout))
            .user_agent(concat!("passGUI/", env!("CARGO_PKG_VERSION")));
        if loopback {
            config = config.proxy(None);
        }
        Ok(Self {
            conn,
            key,
            agent: config.build().new_agent(),
            timeout,
            next_id: 0,
            session: None,
            protocol: None,
        })
    }

    pub fn connection(&self) -> &Connection {
        &self.conn
    }

    pub fn key(&self) -> &ApiKey {
        &self.key
    }

    /// The organization runs are scoped to (the API key's, once known).
    pub fn set_organization(&mut self, organization: &str) {
        self.conn.organization = organization.trim().to_owned();
    }

    /// MCP `initialize`; returns the server's name and version.
    pub fn initialize(&mut self) -> Result<String, VaultError> {
        let result = self.rpc(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": { "name": "passGUI", "version": env!("CARGO_PKG_VERSION") },
            }),
        )?;
        let text = |p: &str| result.0.pointer(p).and_then(Value::as_str).unwrap_or("");
        self.protocol = Some(
            Some(text("/protocolVersion"))
                .filter(|v| !v.is_empty())
                .unwrap_or(PROTOCOL_VERSION)
                .to_owned(),
        );
        let server = format!(
            "{} {}",
            text("/serverInfo/name"),
            text("/serverInfo/version")
        );
        drop(result);
        // A notification: a server that doesn't take it still answers the calls that follow.
        let _ = self.post(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
        Ok(server.trim().to_owned())
    }

    /// Who the API key signs in as (`whoami`).
    pub fn whoami(&mut self) -> Result<Identity, VaultError> {
        let me = self.call_tool("whoami", json!({}))?;
        if me.0.get("credential_accepted_by_api") == Some(&Value::Bool(false)) {
            return Err(VaultError::Unauthorized);
        }
        let text = |p: &str| {
            me.0.pointer(p)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned()
        };
        let organization = text("/organization_uuid");
        if organization.is_empty() {
            return Err(VaultError::Protocol);
        }
        let email = text("/email");
        Ok(Identity {
            organization,
            organization_name: text("/organization/name"),
            user: if email.is_empty() {
                text("/username")
            } else {
                email
            },
            server: String::new(),
        })
    }

    /// Every path the key can see under the connection's prefix, sorted (`vault.secret.list`).
    pub fn list(&mut self) -> Result<Vec<SecretSummary>, VaultError> {
        let mut data = Map::new();
        data.insert("limit".into(), MAX_LIST.into());
        if !self.conn.prefix.is_empty() {
            data.insert("prefix".into(), format!("{}/", self.conn.prefix).into());
        }
        let state = self.workflow("vault.secret.list", data)?;
        let items = state
            .0
            .get("items")
            .and_then(Value::as_array)
            .ok_or(VaultError::Protocol)?;
        let mut out: Vec<SecretSummary> = items
            .iter()
            .filter_map(|item| {
                let path = clean_path(item.get("path")?.as_str()?)?;
                Some(SecretSummary {
                    path,
                    version: uint(item, "current_version"),
                    description: string(item, "description"),
                    updated_unix: parse_timestamp(&string(item, "updated_at")).unwrap_or(0),
                })
            })
            .collect();
        out.sort_by_key(|s| s.path.to_ascii_lowercase());
        Ok(out)
    }

    /// A secret's metadata and versions (`vault.secret.metadata.get`); never its value.
    pub fn metadata(&mut self, path: &str) -> Result<SecretDetail, VaultError> {
        let state = self.workflow("vault.secret.metadata.get", path_data(path)?)?;
        let s = &state.0;
        let mut labels: Vec<(String, String)> = s
            .get("custom_metadata")
            .and_then(Value::as_object)
            .map(|m| {
                m.iter()
                    .map(|(k, v)| {
                        let v = v.as_str().map_or_else(|| v.to_string(), str::to_owned);
                        (k.clone(), v)
                    })
                    .collect()
            })
            .unwrap_or_default();
        labels.sort();
        let mut versions: Vec<VersionInfo> = s
            .get("versions")
            .and_then(Value::as_array)
            .map(|vs| {
                vs.iter()
                    .map(|v| VersionInfo {
                        version: uint(v, "version"),
                        state: string(v, "state"),
                        created_at: string(v, "created_at"),
                        created_by: string(v, "created_by"),
                    })
                    .collect()
            })
            .unwrap_or_default();
        versions.sort_by_key(|v| v.version);
        Ok(SecretDetail {
            path: clean_path(&string(s, "path")).unwrap_or_else(|| path.to_owned()),
            version: uint(s, "current_version"),
            max_versions: uint(s, "max_versions"),
            description: string(s, "description"),
            labels,
            versions,
            created_by: string(s, "created_by"),
            updated_by: string(s, "updated_by"),
            rules: s
                .get("rules")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            usage: s.get("usage").filter(|u| !u.is_null()).cloned(),
        })
    }

    /// Stores a new version (`vault.secret.write`); returns its number.
    pub fn write(&mut self, w: &SecretWrite) -> Result<u64, VaultError> {
        let mut data = path_data(&w.path)?;
        data.insert("value".into(), w.value.as_str().into());
        data.insert("cas".into(), w.cas.into());
        // Both are always sent: left out, the vault keeps the old ones, so they couldn't be
        // cleared.
        data.insert("description".into(), w.description.trim().into());
        let labels: Map<String, Value> = w
            .labels
            .iter()
            .filter(|(k, v)| !k.trim().is_empty() && !v.trim().is_empty())
            .map(|(k, v)| (k.trim().to_owned(), Value::from(v.trim())))
            .collect();
        data.insert("custom_metadata".into(), Value::Object(labels));
        let state = self.workflow("vault.secret.write", data)?;
        Ok(uint(&state.0, "version"))
    }

    /// Deletes the path and every version (`vault.secret.metadata.delete`); returns how many
    /// versions went.
    pub fn delete(&mut self, path: &str) -> Result<u64, VaultError> {
        let state = self.workflow("vault.secret.metadata.delete", path_data(path)?)?;
        Ok(uint(&state.0, "versions_removed"))
    }

    /// Replaces the secret's access rules (`vault.secret.rules.set`); none means nobody may
    /// use the value.
    pub fn set_rules(&mut self, path: &str, rules: &[Value]) -> Result<(), VaultError> {
        let mut data = path_data(path)?;
        data.insert("rules".into(), Value::Array(rules.to_vec()));
        self.workflow_explained("vault.secret.rules.set", data)
    }

    /// Replaces where `vault.http.request` may send the secret (`vault.secret.usage.set`);
    /// `Value::Null` removes the binding.
    pub fn set_usage(&mut self, path: &str, usage: &Value) -> Result<(), VaultError> {
        let mut data = path_data(path)?;
        data.insert("usage".into(), usage.clone());
        self.workflow_explained("vault.secret.usage.set", data)
    }

    /// The latest audit events of a path, newest first (`vault.audit.list`).
    pub fn activity(&mut self, path: &str) -> Result<Vec<AuditEvent>, VaultError> {
        let mut data = path_data(path)?;
        data.insert("limit".into(), ACTIVITY_LIMIT.into());
        // The audit log takes no mount: events of the others are left out here.
        let state = self.run("vault.audit.list", data, false, false)?;
        let events = state
            .0
            .get("events")
            .and_then(Value::as_array)
            .ok_or(VaultError::Protocol)?;
        Ok(events
            .iter()
            .filter(|e| {
                let mount = string(e, "mount");
                mount.is_empty() || mount == self.conn.mount
            })
            .map(|e| AuditEvent {
                at: string(e, "at"),
                operation: string(e, "operation"),
                outcome: string(e, "outcome"),
                principal_kind: string(e, "principal_kind"),
                principal_ref: string(e, "principal_ref"),
                reason: string(e, "reason"),
                workflow_type: string(e, "workflow_type"),
                version: e.get("version").and_then(Value::as_u64),
            })
            .collect())
    }

    /// The organization's active saved workflows, by name (`data.composition.list`).
    pub fn saved_workflows(&mut self) -> Result<Vec<SavedWorkflow>, VaultError> {
        let mut out = Vec::new();
        let mut cursor = None;
        for _ in 0..WORKFLOW_PAGES {
            let mut data = Map::new();
            data.insert("heads_only".into(), true.into());
            data.insert("statuses".into(), json!(["active"]));
            data.insert("include_step_types".into(), true.into());
            data.insert("include_validation".into(), false.into());
            data.insert("limit".into(), WORKFLOW_PAGE.into());
            if let Some(cursor) = cursor.take() {
                data.insert("cursor".into(), cursor);
            }
            let mut state = self.run("data.composition.list", data, false, false)?;
            let rows = state
                .0
                .get("compositions")
                .and_then(Value::as_array)
                .ok_or(VaultError::Protocol)?;
            out.extend(rows.iter().filter_map(saved_workflow));
            let more = state.0.get("has_more") == Some(&Value::Bool(true));
            cursor = state
                .0
                .get_mut("next_cursor")
                .map(Value::take)
                .filter(Value::is_string);
            if !more || cursor.is_none() {
                break;
            }
        }
        out.sort_by_cached_key(|w| w.name.to_lowercase());
        Ok(out)
    }

    /// Starts `kind` with `data` (plus the organization and mount) and waits for it to finish;
    /// returns its `state_data`.
    fn workflow(&mut self, kind: &str, data: Map<String, Value>) -> Result<Answer, VaultError> {
        self.run(kind, data, true, false)
    }

    /// [`Self::workflow`] for access changes, which hold no value: a validation failure comes
    /// back with the vault's reason.
    fn workflow_explained(
        &mut self,
        kind: &str,
        data: Map<String, Value>,
    ) -> Result<(), VaultError> {
        self.run(kind, data, true, true).map(drop)
    }

    fn run(
        &mut self,
        kind: &str,
        mut data: Map<String, Value>,
        mount: bool,
        explain: bool,
    ) -> Result<Answer, VaultError> {
        if !self.conn.organization.is_empty() {
            data.insert(
                "organization_uuid".into(),
                self.conn.organization.clone().into(),
            );
        }
        if mount {
            data.insert("mount".into(), self.conn.mount.clone().into());
        }
        let mut run = self.call_tool(
            "start_workflow",
            json!({
                "workflow_type": kind,
                "initial_data": Value::Object(data),
                "triggered_by": "mcp:passgui",
            }),
        )?;
        let deadline = Instant::now() + self.timeout;
        while run.0.get("is_terminal") == Some(&Value::Bool(false)) {
            if Instant::now() >= deadline {
                return Err(VaultError::Timeout);
            }
            std::thread::sleep(Duration::from_millis(200));
            let id = run
                .0
                .get("workflow_id")
                .and_then(Value::as_str)
                .ok_or(VaultError::Protocol)?
                .to_owned();
            run = self.call_tool("get_workflow_status", json!({ "workflow_id": id }))?;
        }
        let status = |k: &str| run.0.get(k).and_then(Value::as_str).unwrap_or("");
        if status("state_name") == "failed" || status("terminal_status") == "failed" {
            let state = run.0.get("state_data");
            return Err(match explain.then(|| validation_reason(state)).flatten() {
                Some(why) => VaultError::Invalid(why),
                None => failure(state),
            });
        }
        if run.0.get("state_data").is_none() {
            return Err(VaultError::Protocol);
        }
        let state = run.0.get_mut("state_data").map(Value::take);
        Ok(Answer(state.unwrap_or(Value::Null)))
    }

    /// `tools/call`: the tool's JSON output.
    fn call_tool(&mut self, name: &str, arguments: Value) -> Result<Answer, VaultError> {
        let mut result = self.rpc(
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
        )?;
        let is_error = result.0.get("isError") == Some(&Value::Bool(true));
        let out = match result.0.get_mut("structuredContent") {
            Some(v) if v.is_object() => Answer(v.take()),
            _ => {
                let text = result
                    .0
                    .pointer("/content/0/text")
                    .and_then(Value::as_str)
                    .ok_or(VaultError::Protocol)?;
                Answer(serde_json::from_str(text).unwrap_or(Value::Null))
            }
        };
        // A refusal before any run: `{"code": "WORKFLOW_NOT_FEATURED", "error": ..., ...}`.
        if out.0.get("state_data").is_none()
            && let Some(code) = out.0.get("code").and_then(Value::as_str)
        {
            return Err(VaultError::Refused(code_or(code, "REFUSED")));
        }
        if is_error {
            return Err(VaultError::Refused("TOOL_ERROR".to_owned()));
        }
        Ok(out)
    }

    /// One JSON-RPC request and its result.
    fn rpc(&mut self, method: &str, params: Value) -> Result<Answer, VaultError> {
        self.next_id += 1;
        let id = self.next_id;
        let mut request = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let text = self.post(&request);
        wipe(&mut request);
        let text = text?;
        let message = if text.0.trim_start().starts_with('{') {
            serde_json::from_str::<Value>(&text.0).ok()
        } else {
            sse_message(&text.0, id)
        };
        let mut message = Answer(message.ok_or(VaultError::Protocol)?);
        if message.0.get("error").is_some() {
            return Err(VaultError::Protocol);
        }
        let result = message.0.get_mut("result").map(Value::take);
        result.map(Answer).ok_or(VaultError::Protocol)
    }

    /// POSTs `request`; returns the answer's body.
    fn post(&mut self, request: &Value) -> Result<Text, VaultError> {
        let body = Zeroizing::new(serde_json::to_vec(request).map_err(|_| VaultError::Protocol)?);
        let auth = Zeroizing::new(format!("Bearer {}", self.key.as_str()));
        let mut req = self
            .agent
            .post(self.conn.url.as_str())
            .header("Authorization", auth.as_str())
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream");
        if let Some(version) = &self.protocol {
            req = req.header("MCP-Protocol-Version", version.as_str());
        }
        if let Some(session) = &self.session {
            req = req.header("Mcp-Session-Id", session.as_str());
        }
        let mut resp = req.send(&body[..]).map_err(transport_error)?;
        let status = resp.status().as_u16();
        if status == 401 || status == 403 {
            return Err(VaultError::Unauthorized);
        }
        if !(200..300).contains(&status) {
            return Err(VaultError::Http(status));
        }
        if let Some(session) = resp
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
        {
            self.session = Some(session.to_owned());
        }
        let text = resp
            .body_mut()
            .with_config()
            .limit(MAX_BODY)
            .read_to_string()
            .map_err(transport_error)?;
        Ok(Text(Zeroizing::new(text)))
    }
}

/// A response body, wiped on drop.
struct Text(Zeroizing<String>);

fn path_data(path: &str) -> Result<Map<String, Value>, VaultError> {
    let path = clean_path(path).ok_or(VaultError::NotFound)?;
    let mut data = Map::new();
    data.insert("path".into(), path.into());
    Ok(data)
}

fn string(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").to_owned()
}

/// A row of `data.composition.list`: its recipe's title, when it has one, names it.
fn saved_workflow(row: &Value) -> Option<SavedWorkflow> {
    let orn = string(row, "orn");
    let title = row
        .pointer("/metadata/recipe/title")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let name = if title.is_empty() {
        string(row, "name")
    } else {
        title.to_owned()
    };
    (!orn.is_empty() && !name.is_empty()).then(|| SavedWorkflow {
        orn,
        name,
        about: string(row, "description"),
        step_types: row
            .get("step_types")
            .and_then(Value::as_array)
            .map(|steps| {
                steps
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default(),
    })
}

fn uint(v: &Value, key: &str) -> u64 {
    v.get(key).and_then(Value::as_u64).unwrap_or(0)
}

/// `code` when it is a plain error code (`VAULT_NOT_FOUND`, `ValidationError`), else `fallback`:
/// the vault's free text may echo what was sent.
fn code_or(code: &str, fallback: &str) -> String {
    let upper = code
        .bytes()
        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_');
    let word = code.bytes().all(|b| b.is_ascii_alphanumeric());
    if !code.is_empty() && code.len() <= 64 && (upper || word) {
        code.to_owned()
    } else {
        fallback.to_owned()
    }
}

/// A failed run's error, from its `failure_reason` (or `failure_type`).
fn failure(state: Option<&Value>) -> VaultError {
    let field = |k: &str| {
        state
            .and_then(|s| s.get(k))
            .and_then(Value::as_str)
            .unwrap_or("")
    };
    match field("failure_reason") {
        "VAULT_NOT_FOUND" => VaultError::NotFound,
        "VAULT_CONFLICT" => VaultError::Conflict,
        "VAULT_ACCESS_DENIED" => VaultError::AccessDenied,
        reason if code_or(reason, "") == reason && reason.contains('_') => {
            VaultError::Refused(reason.to_owned())
        }
        _ => VaultError::Refused(code_or(field("failure_type"), "FAILED")),
    }
}

/// What a `ValidationError` run says was wrong, shortened.
fn validation_reason(state: Option<&Value>) -> Option<String> {
    let field = |k: &str| state?.get(k)?.as_str();
    if field("failure_type")? != "ValidationError" {
        return None;
    }
    let why = field("failure_reason")?;
    let why = why.strip_prefix("Validation failed: ").unwrap_or(why);
    Some(why.chars().take(240).collect())
}

fn transport_error(e: ureq::Error) -> VaultError {
    match e {
        ureq::Error::Timeout(_) => VaultError::Timeout,
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) => VaultError::Tls,
        ureq::Error::RequireHttpsOnly(_) => {
            VaultError::InvalidUrl("Use https://: passGUI sends the API key over TLS only.")
        }
        ureq::Error::BodyExceedsLimit(_) => VaultError::Protocol,
        ureq::Error::Io(io) => match io.kind() {
            std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => VaultError::Timeout,
            // rustls reports a certificate it won't trust as invalid data.
            std::io::ErrorKind::InvalidData => VaultError::Tls,
            _ => VaultError::Network,
        },
        _ => VaultError::Network,
    }
}

/// The JSON-RPC answer to request `id` in a server-sent event stream.
fn sse_message(body: &str, id: u64) -> Option<Value> {
    let mut data = Zeroizing::new(String::new());
    for line in body.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)) {
        if line.is_empty() {
            if let Some(v) = take_event(&mut data, id) {
                return Some(v);
            }
        } else if let Some(d) = line.strip_prefix("data:") {
            if !data.is_empty() {
                data.push('\n');
            }
            data.push_str(d.strip_prefix(' ').unwrap_or(d));
        }
    }
    take_event(&mut data, id)
}

fn take_event(data: &mut Zeroizing<String>, id: u64) -> Option<Value> {
    if data.is_empty() {
        return None;
    }
    let parsed = serde_json::from_str::<Value>(data).ok();
    data.zeroize();
    let mut v = parsed?;
    let answers = v.get("id").and_then(Value::as_u64) == Some(id)
        && (v.get("result").is_some() || v.get("error").is_some());
    if answers {
        Some(v)
    } else {
        wipe(&mut v);
        None
    }
}

/// Seconds since the epoch for an RFC 3339 time (`2026-12-18T14:20:50.340275+00:00`).
pub fn parse_timestamp(s: &str) -> Option<u64> {
    let num = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, mo, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (h, mi, se) = (num(11..13)?, num(14..16)?, num(17..19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 60 {
        return None;
    }
    let rest = s.get(19..)?;
    let rest = rest
        .strip_prefix('.')
        .map_or(rest, |r| r.trim_start_matches(|c: char| c.is_ascii_digit()));
    let offset = match rest.as_bytes().first() {
        None | Some(b'Z' | b'z') => 0,
        Some(sign @ (b'+' | b'-')) => {
            let oh = rest.get(1..3)?.parse::<i64>().ok()?;
            let om = rest.get(4..6)?.parse::<i64>().ok()?;
            let off = oh * 3600 + om * 60;
            if *sign == b'+' { off } else { -off }
        }
        _ => return None,
    };
    let secs = days_from_civil(y, mo, d) * 86_400 + h * 3600 + mi * 60 + se - offset;
    u64::try_from(secs).ok()
}

/// Days since 1970-01-01 (Howard Hinnant's `days_from_civil`).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// "2026-12-18" (UTC) for seconds since the epoch (Howard Hinnant's `civil_from_days`).
pub fn date_of(unix: u64) -> String {
    let days = (unix / 86_400) as i64 + 719_468;
    let era = days.div_euclid(146_097);
    let doe = days - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// "2026-12-18 14:20 UTC" for an RFC 3339 time in UTC; other offsets keep theirs.
pub fn short_time(s: &str) -> String {
    let Some(day_time) = s.get(..16) else {
        return s.to_owned();
    };
    let day_time = day_time.replacen('T', " ", 1);
    let utc = s.ends_with("+00:00") || s.ends_with('Z') || s.ends_with('z');
    if utc {
        format!("{day_time} UTC")
    } else {
        let offset = s.get(s.len().saturating_sub(6)..).unwrap_or("");
        format!("{day_time} {offset}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sends_the_key_only_over_tls_or_to_this_computer() {
        assert!(check_url("https://mcp.orkestia.dev/mcp").is_ok());
        assert!(check_url("HTTPS://mcp.orkestia.dev:8443/mcp").is_ok());
        assert!(check_url("http://127.0.0.1:9000/mcp").is_ok());
        assert!(check_url("http://localhost/mcp").is_ok());
        assert!(check_url("http://[::1]:9000/mcp").is_ok());
        assert!(check_url("http://mcp.orkestia.dev/mcp").is_err());
        assert!(check_url("http://127.0.0.1.example.org/mcp").is_err());
        assert!(check_url("https://user:pw@mcp.orkestia.dev/mcp").is_err());
        assert!(check_url("ftp://mcp.orkestia.dev").is_err());
        assert!(check_url("mcp.orkestia.dev").is_err());
        assert!(check_url("https:///mcp").is_err());
    }

    #[test]
    fn describes_and_keys_a_connection() {
        let conn = Connection {
            url: " https://mcp.orkestia.dev/mcp ".into(),
            organization: "0F1E2D3C-4B5A-6978-8796-A5B4C3D2E1F0".into(),
            mount: " ".into(),
            prefix: "/team/ops/".into(),
        }
        .normalized();
        assert_eq!(conn.mount, "kv");
        assert_eq!(conn.prefix, "team/ops");
        assert_eq!(conn.describe(), "kv on mcp.orkestia.dev");
        assert_eq!(
            conn.account(),
            "https://mcp.orkestia.dev/mcp#0f1e2d3c4b5a69788796a5b4c3d2e1f0"
        );
        assert!(same_org(
            "0f1e2d3c4b5a69788796a5b4c3d2e1f0",
            "0F1E2D3C-4B5A-6978-8796-A5B4C3D2E1F0"
        ));
        assert!(conn.is_tls());
    }

    #[test]
    fn cleans_paths() {
        assert_eq!(
            clean_path("/aws/prod/deploy/").as_deref(),
            Some("aws/prod/deploy")
        );
        assert_eq!(clean_path("deploy").as_deref(), Some("deploy"));
        assert_eq!(clean_path(""), None);
        assert_eq!(clean_path("aws//prod"), None);
        assert_eq!(clean_path("aws/../prod"), None);
        assert_eq!(clean_path("aws/ /prod"), None);
    }

    #[test]
    fn reads_the_answer_to_its_request_from_an_event_stream() {
        let body = "event: message\r\ndata: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\"}\r\n\r\n\
                    event: message\r\ndata: {\"jsonrpc\":\"2.0\",\"id\":7,\r\ndata: \"result\":{\"ok\":true}}\r\n\r\n";
        let v = sse_message(body, 7).expect("the answer to 7");
        assert_eq!(v["result"]["ok"], true);
        assert!(sse_message(body, 8).is_none());
    }

    #[test]
    fn maps_vault_failures_to_errors_without_echoing_text() {
        let state = |reason: &str, kind: &str| json!({ "failure_reason": reason, "failure_type": kind, "value": "[VAULT:wf:value]" });
        assert_eq!(
            failure(Some(&state("VAULT_NOT_FOUND", "VaultNotFound"))),
            VaultError::NotFound
        );
        assert_eq!(
            failure(Some(&state("VAULT_CONFLICT", "VaultConflict"))),
            VaultError::Conflict
        );
        assert_eq!(
            failure(Some(&state("VAULT_QUOTA_EXCEEDED", "VaultQuota"))),
            VaultError::Refused("VAULT_QUOTA_EXCEEDED".into())
        );
        // Free text (which may quote the request) gives way to the failure type.
        let e = failure(Some(&state(
            "Validation failed: path: 'secret-ish' is bad",
            "ValidationError",
        )));
        assert_eq!(e, VaultError::Refused("ValidationError".into()));
        assert!(!e.to_string().contains("secret-ish"));
        assert_eq!(failure(None), VaultError::Refused("FAILED".into()));
        assert_eq!(
            code_or("WORKFLOW_NOT_FEATURED", "X"),
            "WORKFLOW_NOT_FEATURED"
        );
        assert_eq!(code_or("not a code!", "X"), "X");
    }

    #[test]
    fn parses_vault_timestamps() {
        assert_eq!(parse_timestamp("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            parse_timestamp("2026-12-18T14:20:50.340275+00:00"),
            Some(1_797_603_650)
        );
        assert_eq!(
            parse_timestamp("2026-12-18T11:20:50-03:00"),
            parse_timestamp("2026-12-18T14:20:50Z")
        );
        assert_eq!(parse_timestamp("2024-02-29T00:00:00Z"), Some(1_709_164_800));
        assert_eq!(date_of(0), "1970-01-01");
        assert_eq!(date_of(1_709_164_800 + 86_399), "2024-02-29");
        assert_eq!(date_of(1_798_761_600), "2027-01-01");
        assert_eq!(parse_timestamp("yesterday"), None);
        assert_eq!(parse_timestamp("2026-13-01T00:00:00Z"), None);
        assert_eq!(
            short_time("2026-12-18T14:20:50.340275+00:00"),
            "2026-12-18 14:20 UTC"
        );
        assert_eq!(
            short_time("2026-12-18T11:20:50-03:00"),
            "2026-12-18 11:20 -03:00"
        );
    }

    #[test]
    fn keys_and_values_stay_out_of_debug_output() {
        let key = ApiKey::new("  ork_live_0123456789  ");
        assert_eq!(key.as_str(), "ork_live_0123456789");
        assert_eq!(format!("{key:?}"), "ApiKey(..)");
        let write = SecretWrite {
            path: "aws/prod/deploy".into(),
            value: SecretValue::new("hunter2-value"),
            cas: 3,
            description: String::new(),
            labels: Vec::new(),
        };
        let shown = format!("{write:?}");
        assert!(shown.contains("SecretValue(..)"));
        assert!(!shown.contains("hunter2-value"));
    }

    #[test]
    fn answers_are_wiped_when_dropped() {
        let mut v = json!({ "token": "s3cret", "nested": ["s3cret"] });
        wipe(&mut v);
        assert_eq!(v["token"], "");
        assert_eq!(v["nested"][0], "");
    }
}
