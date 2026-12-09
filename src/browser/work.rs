//! The vault worker's side of browser requests: it decrypts, signs and stores, then answers the
//! browser directly. Private keys are decoded only here, for the moment of signing.

use super::protocol::{Reply, code};
use super::requests::{CreateTarget, same_credential};
use crate::pass_format::ParsedEntry;
use crate::passkey::webauthn::{self, NewCredential, Verification};
use crate::passkey::{PasskeyError, b64, now_timestamp};
use crate::totp::TotpConfig;
use crate::vault::PassBackend;
use crate::worker::WorkerResponse;
use serde_json::json;
use std::time::{Instant, UNIX_EPOCH};

#[derive(Debug)]
pub struct SignIn {
    pub path: String,
    pub rp_id: String,
    pub client_data_hash: [u8; 32],
    pub allow: Vec<String>,
    pub verification: Verification,
    /// Shown by Touch ID on macOS.
    pub confirm: String,
    /// The site's deadline: Touch ID gives up with it.
    pub deadline: Instant,
    /// Ask for Touch ID (see `AppState::passkey_touch_id`).
    pub touch_id: bool,
    pub reply: Reply,
}

#[derive(Debug)]
pub struct Creation {
    pub target: CreateTarget,
    pub rp_id: String,
    pub rp_name: Option<String>,
    pub user_handle: Vec<u8>,
    pub user_name: Option<String>,
    pub user_display_name: Option<String>,
    pub algorithms: Vec<i64>,
    pub client_data_hash: [u8; 32],
    pub verification: Verification,
    pub confirm: String,
    /// The site's deadline: Touch ID gives up with it.
    pub deadline: Instant,
    /// Ask for Touch ID (see `AppState::passkey_touch_id`).
    pub touch_id: bool,
    pub reply: Reply,
}

/// What a browser request did to an entry, for the site index and a toast.
#[derive(Debug)]
pub struct Outcome {
    pub path: String,
    pub modified_unix: u64,
    /// The entry as now stored, to index; `None` when the request failed.
    pub entry: Option<Box<ParsedEntry>>,
    pub message: String,
    pub is_error: bool,
    /// The store gained or changed an entry.
    pub stored: bool,
}

impl Outcome {
    fn failed(path: String, message: impl Into<String>) -> Self {
        Self {
            path,
            modified_unix: 0,
            entry: None,
            message: message.into(),
            is_error: true,
            stored: false,
        }
    }
}

/// On macOS, where Touch ID is set up, approving in passGUI also takes a touch, until the
/// site stops waiting: past `deadline` the sheet is taken down and the request fails.
fn touch_confirms(reason: &str, deadline: Instant) -> bool {
    #[cfg(target_os = "macos")]
    if passgui_touchid::biometrics_available() {
        let left = deadline.saturating_duration_since(Instant::now());
        return !left.is_zero() && passgui_touchid::confirm(reason, left);
    }
    let _ = (reason, deadline);
    true
}

fn error_code(e: &PasskeyError) -> &'static str {
    match e {
        PasskeyError::Origin(_) => code::SECURITY,
        PasskeyError::UnsupportedAlgorithm => code::NOT_SUPPORTED,
        PasskeyError::InvalidField(_) | PasskeyError::InvalidKey(_) => code::FAILED,
    }
}

pub fn modified_unix(backend: &PassBackend, path: &str) -> u64 {
    std::fs::metadata(backend.store_dir().join(format!("{path}.gpg")))
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs())
}

pub fn sign_in(backend: &PassBackend, req: SignIn) -> WorkerResponse {
    WorkerResponse::Browser(sign_in_outcome(backend, req))
}

fn sign_in_outcome(backend: &PassBackend, req: SignIn) -> Outcome {
    let SignIn {
        path,
        rp_id,
        client_data_hash,
        allow,
        verification,
        confirm,
        deadline,
        touch_id,
        reply,
    } = req;
    if touch_id && !touch_confirms(&confirm, deadline) {
        reply.err(code::NOT_ALLOWED, "Touch ID was cancelled.");
        return Outcome::failed(path, "Sign-in cancelled");
    }
    let entry = match backend.show(&path) {
        Ok(raw) => ParsedEntry::parse(&raw),
        Err(e) => {
            reply.err(code::FAILED, &e);
            let message = format!("Couldn't decrypt {path}: {e}");
            return Outcome::failed(path, message);
        }
    };
    let Some(passkey) = entry.passkey.as_ref() else {
        reply.err(code::NO_CREDENTIALS, "That entry holds no passkey.");
        let message = format!("{path} holds no passkey");
        return Outcome::failed(path, message);
    };
    if !allow.is_empty()
        && !allow
            .iter()
            .any(|a| same_credential(a, &passkey.credential_id))
    {
        reply.err(
            code::NO_CREDENTIALS,
            "The site didn't ask for this passkey.",
        );
        return Outcome::failed(path, "The site asked for another passkey");
    }
    match webauthn::get_assertion(passkey, &rp_id, &client_data_hash, verification) {
        Ok(a) => {
            reply.ok(json!({
                "credentialId": b64(&a.credential_id),
                "authenticatorData": b64(&a.authenticator_data),
                "signature": b64(&a.signature),
                "userHandle": b64(&a.user_handle),
            }));
            Outcome {
                modified_unix: modified_unix(backend, &path),
                message: format!("Signed in to {rp_id} with a passkey"),
                path,
                entry: Some(Box::new(entry)),
                is_error: false,
                stored: false,
            }
        }
        Err(e) => {
            reply.err(error_code(&e), &e);
            Outcome::failed(path, format!("Passkey sign-in failed: {e}"))
        }
    }
}

pub fn create(backend: &PassBackend, req: Creation) -> WorkerResponse {
    WorkerResponse::Browser(create_outcome(backend, req))
}

fn create_outcome(backend: &PassBackend, req: Creation) -> Outcome {
    let Creation {
        target,
        rp_id,
        rp_name,
        user_handle,
        user_name,
        user_display_name,
        algorithms,
        client_data_hash,
        verification,
        confirm,
        deadline,
        touch_id,
        reply,
    } = req;
    let path = target.path().to_owned();
    if touch_id && !touch_confirms(&confirm, deadline) {
        reply.err(code::NOT_ALLOWED, "Touch ID was cancelled.");
        return Outcome::failed(path, "Passkey not saved");
    }
    let mut entry = match &target {
        CreateTarget::NewEntry(p) => {
            // `pass insert` overwrites without asking when stdin isn't a terminal.
            if backend.store_dir().join(format!("{p}.gpg")).exists() {
                reply.err(code::FAILED, "An entry already exists there.");
                return Outcome::failed(path, format!("{p} already exists"));
            }
            ParsedEntry::parse("")
        }
        CreateTarget::Attach(p) => match backend.show(p) {
            Ok(raw) => ParsedEntry::parse(&raw),
            Err(e) => {
                reply.err(code::FAILED, &e);
                return Outcome::failed(path, format!("Couldn't decrypt {p}: {e}"));
            }
        },
    };
    if entry.passkey.is_some() {
        reply.err(code::FAILED, "That entry already holds a passkey.");
        let message = format!("{path} already holds a passkey");
        return Outcome::failed(path, message);
    }
    let registration = match webauthn::make_credential(
        &NewCredential {
            rp_id: &rp_id,
            rp_name: rp_name.as_deref(),
            user_handle: &user_handle,
            user_name: user_name.as_deref(),
            user_display_name: user_display_name.as_deref(),
            algorithms: &algorithms,
            client_data_hash: &client_data_hash,
            verification,
        },
        now_timestamp(),
    ) {
        Ok(r) => r,
        Err(e) => {
            reply.err(error_code(&e), &e);
            return Outcome::failed(path, format!("Passkey not saved: {e}"));
        }
    };
    entry.passkey = Some(registration.passkey.clone());
    let content = entry.serialize();
    if let Err(e) = backend.insert_multiline(&path, &content, true) {
        reply.err(code::FAILED, &e);
        return Outcome::failed(path, format!("Passkey not saved: {e}"));
    }
    reply.ok(json!({
        "credentialId": b64(&registration.credential_id),
        "attestationObject": b64(&registration.attestation_object),
        "authenticatorData": b64(&registration.authenticator_data),
        "publicKey": b64(&registration.public_key_spki),
        "publicKeyAlgorithm": registration.algorithm.cose(),
        "transports": ["internal", "hybrid"],
    }));
    Outcome {
        modified_unix: modified_unix(backend, &path),
        message: format!("Saved a passkey for {rp_id} in {path}"),
        path,
        entry: Some(Box::new(ParsedEntry::parse(&content))),
        is_error: false,
        stored: true,
    }
}

pub fn fill(backend: &PassBackend, path: String, reply: Reply) -> WorkerResponse {
    let entry = match backend.show(&path) {
        Ok(raw) => ParsedEntry::parse(&raw),
        Err(e) => {
            reply.err(code::FAILED, &e);
            return WorkerResponse::Browser(Outcome::failed(
                path,
                format!("Couldn't decrypt: {e}"),
            ));
        }
    };
    let totp = entry
        .totp
        .as_ref()
        .and_then(|t| TotpConfig::parse(t).ok())
        .map(|cfg| cfg.generate_now());
    reply.ok(json!({
        "username": entry.username,
        "password": entry.secret.as_str(),
        "totp": totp.as_ref().map(|t| t.code.clone()),
        "totpRemaining": totp.as_ref().map(|t| t.remaining_secs),
    }));
    WorkerResponse::Browser(Outcome {
        modified_unix: modified_unix(backend, &path),
        message: format!("Filled {path} in the browser"),
        path,
        entry: Some(Box::new(entry)),
        is_error: false,
        stored: false,
    })
}
