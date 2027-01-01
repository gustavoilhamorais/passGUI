//! The messages between the browser extension and passGUI, relayed unchanged by
//! `passgui-native-host`. Each request is a JSON object with a numeric `id` and a `type`; each
//! response repeats the `id` and has `"ok": true` with the result's fields, or `"ok": false`
//! with an `error` code and a human `message`.
//!
//! Binary values (credential IDs, user handles, `clientDataJSON`, signatures) are base64url
//! without padding, as in WebAuthn's JSON forms (`PublicKeyCredentialCreationOptionsJSON`).

use serde::Deserialize;
use serde_json::{Value, json};
use std::fmt;
use std::sync::mpsc::Sender;

pub const PROTOCOL_VERSION: u32 = 1;

/// Error codes, which the extension maps to `DOMException` names or popup states.
pub mod code {
    /// Denied, timed out or cancelled: `NotAllowedError`.
    pub const NOT_ALLOWED: &str = "not_allowed";
    /// The site excluded a passkey passGUI holds: `InvalidStateError`.
    pub const INVALID_STATE: &str = "invalid_state";
    /// The origin may not use the rpId: `SecurityError`.
    pub const SECURITY: &str = "security";
    /// No algorithm passGUI supports: `NotSupportedError`.
    pub const NOT_SUPPORTED: &str = "not_supported";
    /// passGUI has no passkey for the site: the browser's own WebAuthn takes over.
    pub const NO_CREDENTIALS: &str = "no_credentials";
    /// The user chose another device or security key in passGUI's prompt.
    pub const FALLBACK: &str = "fallback";
    /// Another passkey request is waiting for the user.
    pub const BUSY: &str = "busy";
    /// No vault is set up yet (the onboarding is open).
    pub const NO_VAULT: &str = "no_vault";
    pub const NOT_FOUND: &str = "not_found";
    pub const BAD_REQUEST: &str = "bad_request";
    pub const FAILED: &str = "failed";
}

#[derive(Debug, Deserialize)]
pub struct Envelope {
    pub id: u64,
    #[serde(flatten)]
    pub request: Request,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    /// Version handshake; answered like `status`. Older extensions omit `version` and `browser`.
    Hello {
        #[serde(default)]
        version: Option<String>,
        #[serde(default)]
        browser: Option<String>,
    },
    Status,
    /// Opens passGUI's window.
    Show,
    /// Entries for the page at `url`, by name only: nothing is decrypted.
    ListLogins {
        url: String,
    },
    /// The username, password and current one-time code of `path`, for the page at `url`.
    Fill {
        url: String,
        path: String,
    },
    WebauthnCreate {
        origin: String,
        #[serde(rename = "clientDataJSON")]
        client_data_json: String,
        options: CreationOptions,
    },
    WebauthnGet {
        origin: String,
        #[serde(rename = "clientDataJSON")]
        client_data_json: String,
        options: RequestOptions,
    },
    /// The page aborted request `target` (its `AbortSignal` fired).
    Cancel {
        target: u64,
    },
    /// Drives the updater in end-to-end tests (`--features update-test` only).
    #[cfg(feature = "update-test")]
    UpdateTest {
        action: String,
    },
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreationOptions {
    #[serde(default)]
    pub rp: RpEntity,
    pub user: UserEntity,
    #[serde(default)]
    pub pub_key_cred_params: Vec<CredentialParameter>,
    #[serde(default)]
    pub exclude_credentials: Vec<CredentialDescriptor>,
    #[serde(default)]
    pub timeout: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
pub struct RpEntity {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserEntity {
    /// The user handle, base64url.
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CredentialParameter {
    #[serde(rename = "type", default)]
    pub kind: String,
    pub alg: i64,
}

#[derive(Debug, Deserialize)]
pub struct CredentialDescriptor {
    /// The credential ID, base64url.
    pub id: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestOptions {
    #[serde(default)]
    pub rp_id: Option<String>,
    #[serde(default)]
    pub allow_credentials: Vec<CredentialDescriptor>,
    #[serde(default)]
    pub timeout: Option<u64>,
}

impl CreationOptions {
    /// `pubKeyCredParams` algorithms of type `public-key`, in the site's order.
    pub fn algorithms(&self) -> Vec<i64> {
        self.pub_key_cred_params
            .iter()
            .filter(|p| p.kind.is_empty() || p.kind == "public-key")
            .map(|p| p.alg)
            .collect()
    }
}

/// Where a connection's responses go: the IPC writer of the socket the request came in on.
#[derive(Clone, Debug)]
pub struct Outbox {
    /// Tells connections apart, so `cancel` only reaches its own requests.
    pub conn: u64,
    pub tx: Sender<Value>,
}

/// A response passGUI owes the browser for one request. Answer it with [`Reply::ok`] or
/// [`Reply::err`]; if it is dropped unanswered (a prompt dismissed, the app quitting) the
/// browser hears `not_allowed`, so a page never waits on a request passGUI forgot.
pub struct Reply {
    id: u64,
    out: Option<Outbox>,
}

impl Reply {
    pub fn new(id: u64, out: Outbox) -> Self {
        Self { id, out: Some(out) }
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn conn(&self) -> u64 {
        self.out.as_ref().map_or(0, |o| o.conn)
    }

    /// `fields` must be a JSON object; `id` and `ok` are added to it.
    pub fn ok(mut self, fields: Value) {
        let mut body = match fields {
            Value::Object(map) => map,
            _ => serde_json::Map::new(),
        };
        body.insert("id".into(), json!(self.id));
        body.insert("ok".into(), json!(true));
        self.send(Value::Object(body));
    }

    pub fn err(mut self, code: &str, message: impl fmt::Display) {
        let body =
            json!({ "id": self.id, "ok": false, "error": code, "message": message.to_string() });
        self.send(body);
    }

    fn send(&mut self, body: Value) {
        if let Some(out) = self.out.take() {
            // The connection may be gone (the tab closed); nobody is left to tell.
            let _ = out.tx.send(body);
        }
    }
}

impl Drop for Reply {
    fn drop(&mut self) {
        if self.out.is_some() {
            let id = self.id;
            self.send(json!({
                "id": id,
                "ok": false,
                "error": code::NOT_ALLOWED,
                "message": "The request was dismissed in passGUI.",
            }));
        }
    }
}

impl fmt::Debug for Reply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Reply(#{} on {})", self.id, self.conn())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn outbox() -> (Outbox, mpsc::Receiver<Value>) {
        let (tx, rx) = mpsc::channel();
        (Outbox { conn: 3, tx }, rx)
    }

    #[test]
    fn parses_each_request_type() {
        let get: Envelope = serde_json::from_str(
            r#"{"v":1,"id":4,"type":"webauthn_get","origin":"https://github.com","clientDataJSON":"e30",
                "options":{"rpId":"github.com","allowCredentials":[{"id":"Y3JlZA","type":"public-key"}],"userVerification":"required"}}"#,
        )
        .unwrap();
        assert_eq!(get.id, 4);
        let Request::WebauthnGet { options, .. } = get.request else {
            panic!()
        };
        assert_eq!(options.rp_id.as_deref(), Some("github.com"));
        assert_eq!(options.allow_credentials[0].id, "Y3JlZA");

        let create: Envelope = serde_json::from_str(
            r#"{"id":5,"type":"webauthn_create","origin":"https://github.com","clientDataJSON":"e30",
                "options":{"rp":{"name":"GitHub"},"user":{"id":"dQ","name":"alice","displayName":"Alice"},
                "pubKeyCredParams":[{"type":"public-key","alg":-8},{"type":"public-key","alg":-7}],
                "excludeCredentials":[],"timeout":60000}}"#,
        )
        .unwrap();
        let Request::WebauthnCreate { options, .. } = create.request else {
            panic!()
        };
        assert_eq!(options.algorithms(), vec![-8, -7]);
        assert_eq!(options.user.display_name.as_deref(), Some("Alice"));
        assert_eq!(options.rp.id, None);

        for raw in [
            r#"{"id":1,"type":"hello"}"#,
            r#"{"id":1,"type":"hello","version":"0.3.0"}"#,
            r#"{"id":1,"type":"hello","version":"0.4.1","browser":"chromium"}"#,
            r#"{"id":1,"type":"status"}"#,
            r#"{"id":1,"type":"show"}"#,
            r#"{"id":1,"type":"list_logins","url":"https://github.com/login"}"#,
            r#"{"id":1,"type":"fill","url":"https://github.com","path":"web/github.com"}"#,
            r#"{"id":1,"type":"cancel","target":5}"#,
        ] {
            serde_json::from_str::<Envelope>(raw).unwrap_or_else(|e| panic!("{raw}: {e}"));
        }
        assert!(serde_json::from_str::<Envelope>(r#"{"id":1,"type":"rm_rf"}"#).is_err());
    }

    #[test]
    fn replies_carry_the_id_and_a_dropped_reply_denies() {
        let (out, rx) = outbox();
        Reply::new(7, out.clone()).ok(json!({ "locked": false }));
        assert_eq!(
            rx.recv().unwrap(),
            json!({ "id": 7, "ok": true, "locked": false })
        );

        Reply::new(8, out.clone()).err(code::BUSY, "wait");
        assert_eq!(
            rx.recv().unwrap(),
            json!({ "id": 8, "ok": false, "error": "busy", "message": "wait" })
        );

        drop(Reply::new(9, out));
        let dropped = rx.recv().unwrap();
        assert_eq!(dropped["id"], 9);
        assert_eq!(dropped["error"], "not_allowed");
        assert!(rx.try_recv().is_err(), "exactly one response per request");
    }
}
