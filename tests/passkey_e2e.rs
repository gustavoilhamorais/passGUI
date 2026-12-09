#![forbid(unsafe_code)]
//! Passkeys end to end, against a real pass store and gpg: browser requests as passGUI's socket
//! hands them over, the approval prompt, what the site gets back (checked as a relying party
//! would), the inspector, autofill, and import/export.

use p256::ecdsa::signature::Verifier;
use p256::pkcs8::DecodePublicKey;
use passgui::app_state::{AppState, ModalState};
use passgui::browser::protocol::{Envelope, Outbox};
use passgui::passkey::{b64, unb64};
use passgui::ui::{MIN_WINDOW, view};
use passgui::vault::PassBackend;
use rune::{Env, Key, Runtime, TextEdit};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;
use tempfile::TempDir;

const ORIGIN: &str = "https://webauthn.io";

/// A store whose key has no passphrase, with a login for webauthn.io.
fn store() -> (TempDir, PassBackend) {
    let root = TempDir::new().unwrap();
    let gnupg = root.path().join("gnupg");
    let store = root.path().join("store");
    std::fs::create_dir_all(&gnupg).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&gnupg, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let batch = "Key-Type: RSA\nKey-Length: 2048\nName-Real: PassGUI Passkey Test\n\
                 Name-Email: passkey-test@example.invalid\nExpire-Date: 0\n%no-protection\n%commit\n";
    let mut child = Command::new("gpg")
        .env("GNUPGHOME", &gnupg)
        .args(["--batch", "--pinentry-mode", "loopback", "--gen-key"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(batch.as_bytes())
        .unwrap();
    assert!(child.wait_with_output().unwrap().status.success());
    assert!(
        Command::new("pass")
            .env("GNUPGHOME", &gnupg)
            .env("PASSWORD_STORE_DIR", &store)
            .args(["init", "passkey-test@example.invalid"])
            .output()
            .unwrap()
            .status
            .success()
    );
    let backend = PassBackend::new(store, Some(gnupg));
    backend
        .insert_multiline(
            "websites/webauthn.io",
            "Hunter2!pw\nlogin: alice\nurl: https://webauthn.io/login\notpauth://totp/WebAuthn:alice?secret=JBSWY3DPEHPK3PXP\n",
            false,
        )
        .unwrap();
    (root, backend)
}

fn runtime(backend: &PassBackend) -> Runtime<AppState> {
    // No worker: requests run at once, so every step is deterministic.
    let mut state = AppState::new(backend.clone(), None, None);
    state.passkey_touch_id = false;
    let env = Env {
        system_dark: true,
        scale: 1.0,
    };
    let mut rt = Runtime::new(state, view, (1080.0, 680.0), env);
    rt.frame(0.0);
    rt
}

fn tap(rt: &mut Runtime<AppState>, key: &str) {
    rt.frame(0.0);
    let (x, y) = rt
        .find(key)
        .unwrap_or_else(|| panic!("element '{key}' not found in view"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
}

/// The browser's side of one connection to passGUI.
struct Browser {
    tx: Sender<Value>,
    rx: Receiver<Value>,
    next: u64,
}

impl Browser {
    fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self { tx, rx, next: 1 }
    }

    /// Hands `request` to passGUI as its socket would; returns the request's id.
    fn send(&mut self, rt: &mut Runtime<AppState>, mut request: Value) -> u64 {
        let id = self.next;
        self.next += 1;
        request["id"] = json!(id);
        let envelope: Envelope = serde_json::from_value(request).unwrap();
        let out = Outbox {
            conn: 7,
            tx: self.tx.clone(),
        };
        rt.update(move |s, _| s.handle_browser_request(envelope, out));
        rt.frame(1.0 / 60.0);
        id
    }

    fn answer(&self) -> Value {
        self.rx
            .recv_timeout(Duration::from_secs(10))
            .expect("passGUI answered")
    }

    fn no_answer(&self) {
        assert!(self.rx.try_recv().is_err(), "answered before the user did");
    }
}

fn client_data(kind: &str, origin: &str, challenge: &[u8]) -> String {
    b64(json!({ "type": kind, "challenge": b64(challenge), "origin": origin, "crossOrigin": false })
        .to_string()
        .as_bytes())
}

fn create(user: &str, alg: i64, exclude: &[&str]) -> Value {
    json!({
        "type": "webauthn_create",
        "origin": ORIGIN,
        "clientDataJSON": client_data("webauthn.create", ORIGIN, b"create-challenge"),
        "options": {
            "rp": { "id": "webauthn.io", "name": "WebAuthn.io" },
            "user": { "id": b64(format!("handle-{user}").as_bytes()), "name": user, "displayName": user.to_uppercase() },
            "pubKeyCredParams": [{ "type": "public-key", "alg": alg }],
            "excludeCredentials": exclude.iter().map(|id| json!({ "type": "public-key", "id": id })).collect::<Vec<_>>(),
            "timeout": 60000
        }
    })
}

fn get(allow: &[&str], challenge: &[u8]) -> Value {
    json!({
        "type": "webauthn_get",
        "origin": ORIGIN,
        "clientDataJSON": client_data("webauthn.get", ORIGIN, challenge),
        "options": {
            "rpId": "webauthn.io",
            "allowCredentials": allow.iter().map(|id| json!({ "type": "public-key", "id": id })).collect::<Vec<_>>()
        }
    })
}

/// What a relying party checks of an assertion: the rpId hash, the flags, and the signature
/// over authenticatorData ‖ SHA-256(clientDataJSON) with the key it registered.
fn rp_verifies(registered: &Value, request: &Value, assertion: &Value) -> bool {
    let auth_data = unb64(assertion["authenticatorData"].as_str().unwrap()).unwrap();
    assert_eq!(
        auth_data[..32],
        Sha256::digest(b"webauthn.io")[..],
        "rpIdHash"
    );
    assert_eq!(auth_data[32] & 0x05, 0x05, "user present and verified");
    let client_data = unb64(request["clientDataJSON"].as_str().unwrap()).unwrap();
    let mut signed = auth_data;
    signed.extend_from_slice(&Sha256::digest(&client_data));
    let spki = unb64(registered["publicKey"].as_str().unwrap()).unwrap();
    let sig = unb64(assertion["signature"].as_str().unwrap()).unwrap();
    match registered["publicKeyAlgorithm"].as_i64() {
        Some(-7) => {
            let vk = p256::ecdsa::VerifyingKey::from_public_key_der(&spki).unwrap();
            let sig = p256::ecdsa::DerSignature::from_bytes(&sig).unwrap();
            vk.verify(&signed, &sig).is_ok()
        }
        Some(-8) => {
            let vk = ed25519_dalek::VerifyingKey::from_public_key_der(&spki).unwrap();
            let sig = ed25519_dalek::Signature::from_slice(&sig).unwrap();
            vk.verify(&signed, &sig).is_ok()
        }
        other => panic!("unexpected algorithm {other:?}"),
    }
}

fn register(rt: &mut Runtime<AppState>, browser: &mut Browser, user: &str, alg: i64) -> Value {
    browser.send(rt, create(user, alg, &[]));
    assert!(rt.find("passkey-prompt").is_some(), "the prompt is up");
    browser.no_answer();
    tap(rt, "passkey-approve-btn");
    let answer = browser.answer();
    assert_eq!(answer["ok"], true, "{answer}");
    assert!(rt.state.passkey_prompt.is_none());
    answer
}

#[test]
fn registers_and_signs_in_with_both_algorithms() {
    let (_tmp, backend) = store();
    let mut rt = runtime(&backend);
    let mut browser = Browser::new();

    let alice = register(&mut rt, &mut browser, "alice", -7);
    assert_eq!(alice["publicKeyAlgorithm"], -7);
    let alice_id = alice["credentialId"].as_str().unwrap().to_owned();
    let stored = backend
        .show("passkeys/webauthn.io/alice")
        .expect("stored as a new entry");
    assert!(stored.contains("passkeyRpId: webauthn.io"));
    assert!(stored.contains(&format!("passkeyCredentialId: {alice_id}")));
    assert!(stored.contains("passkeyAlgorithm: ES256"));
    assert!(
        rt.state
            .entries
            .iter()
            .any(|e| e.path == "passkeys/webauthn.io/alice"),
        "the list shows the new entry"
    );

    // The attestation object's authData carries the credential and is flagged UP UV BE AT.
    let auth = unb64(alice["authenticatorData"].as_str().unwrap()).unwrap();
    assert_eq!(auth[32] & 0x45, 0x45);
    assert_eq!(unb64(&alice_id).unwrap(), auth[55..55 + 16]);

    let request = get(&[&alice_id], b"sign-in-1");
    browser.send(&mut rt, request.clone());
    assert!(rt.find("passkey-account-0").is_some());
    browser.no_answer();
    tap(&mut rt, "passkey-approve-btn");
    let assertion = browser.answer();
    assert_eq!(assertion["ok"], true, "{assertion}");
    assert_eq!(assertion["credentialId"], alice_id);
    assert_eq!(
        unb64(assertion["userHandle"].as_str().unwrap()).unwrap(),
        b"handle-alice"
    );
    assert!(rp_verifies(&alice, &request, &assertion));
    let mut forged = request.clone();
    forged["clientDataJSON"] = json!(client_data("webauthn.get", ORIGIN, b"another-challenge"));
    assert!(
        !rp_verifies(&alice, &forged, &assertion),
        "bound to its challenge"
    );

    // An Ed25519 passkey, then a sign-in that lets the user pick between the two.
    let bob = register(&mut rt, &mut browser, "bob", -8);
    assert_eq!(bob["publicKeyAlgorithm"], -8);
    let request = get(&[], b"sign-in-2");
    browser.send(&mut rt, request.clone());
    assert!(
        rt.find("passkey-account-1").is_some(),
        "both accounts offered"
    );
    let bob_row = rt
        .state
        .passkey_prompt
        .as_ref()
        .map(|p| match &p.kind {
            passgui::browser::requests::PromptKind::SignIn { accounts, .. } => {
                accounts.iter().position(|a| a.user_name == "bob").unwrap()
            }
            _ => panic!("a sign-in prompt"),
        })
        .unwrap();
    tap(&mut rt, &format!("passkey-account-{bob_row}"));
    tap(&mut rt, "passkey-approve-btn");
    let assertion = browser.answer();
    assert_eq!(assertion["credentialId"], bob["credentialId"]);
    assert!(rp_verifies(&bob, &request, &assertion));

    // Registering again an account the site already has: the site learns it, on approval.
    browser.send(&mut rt, create("alice", -7, &[&alice_id]));
    tap(&mut rt, "passkey-approve-btn");
    assert_eq!(browser.answer()["error"], "invalid_state");

    // A sign-in for a passkey passGUI doesn't hold goes to the browser's own WebAuthn.
    browser.send(&mut rt, get(&[&b64(b"some-security-key")], b"x"));
    assert_eq!(browser.answer()["error"], "no_credentials");
    assert!(rt.state.passkey_prompt.is_none());
}

#[test]
fn refuses_what_the_origin_may_not_ask_before_prompting() {
    let (_tmp, backend) = store();
    let mut rt = runtime(&backend);
    let mut browser = Browser::new();

    let mut evil = create("alice", -7, &[]);
    evil["origin"] = json!("https://evil.example");
    evil["clientDataJSON"] = json!(client_data("webauthn.create", "https://evil.example", b"c"));
    browser.send(&mut rt, evil);
    assert_eq!(browser.answer()["error"], "security");

    let mut plain_http = create("alice", -7, &[]);
    plain_http["origin"] = json!("http://webauthn.io");
    browser.send(&mut rt, plain_http);
    assert_eq!(browser.answer()["error"], "security");

    let mut mismatched = get(&[], b"c");
    mismatched["clientDataJSON"] =
        json!(client_data("webauthn.get", "https://other.example", b"c"));
    browser.send(&mut rt, mismatched);
    assert_eq!(browser.answer()["error"], "bad_request");

    let mut rsa_only = create("alice", -257, &[]);
    rsa_only["options"]["pubKeyCredParams"] = json!([{ "type": "public-key", "alg": -257 }]);
    browser.send(&mut rt, rsa_only);
    assert_eq!(browser.answer()["error"], "not_supported");

    assert!(
        rt.state.passkey_prompt.is_none(),
        "nothing reached the user"
    );
    assert!(backend.show("passkeys/webauthn.io/alice").is_err());
}

#[test]
fn every_way_of_dismissing_the_prompt_answers_the_browser() {
    let (_tmp, backend) = store();
    let mut rt = runtime(&backend);
    let mut browser = Browser::new();

    let deny = |rt: &mut Runtime<AppState>,
                browser: &mut Browser,
                dismiss: &dyn Fn(&mut Runtime<AppState>)| {
        browser.send(rt, create("alice", -7, &[]));
        assert!(rt.state.passkey_prompt.is_some());
        dismiss(rt);
        assert!(rt.state.passkey_prompt.is_none());
        browser.answer()
    };
    let escape = deny(&mut rt, &mut browser, &|rt| {
        rt.key(Key::Escape.into());
        rt.frame(1.0 / 60.0);
    });
    assert_eq!(escape["error"], "not_allowed");
    assert_eq!(
        deny(&mut rt, &mut browser, &|rt| tap(rt, "passkey-prompt-x"))["error"],
        "not_allowed"
    );
    assert_eq!(
        deny(&mut rt, &mut browser, &|rt| tap(rt, "passkey-deny-btn"))["error"],
        "not_allowed"
    );
    assert_eq!(
        deny(&mut rt, &mut browser, &|rt| tap(rt, "passkey-fallback-btn"))["error"],
        "fallback"
    );
    assert_eq!(
        deny(&mut rt, &mut browser, &|rt| rt
            .update(|s, tx| s.lock_vault(Some(tx))))["error"],
        "not_allowed"
    );

    // One request at a time; the page's AbortSignal cancels its own.
    let first = browser.send(&mut rt, create("alice", -7, &[]));
    browser.send(&mut rt, get(&[], b"c"));
    assert_eq!(browser.answer()["error"], "busy");
    browser.send(&mut rt, json!({ "type": "cancel", "target": first }));
    let mut answers = [browser.answer(), browser.answer()];
    answers.sort_by_key(|a| a["id"].as_u64());
    assert_eq!(answers[0]["id"], first);
    assert_eq!(answers[0]["error"], "not_allowed");
    assert_eq!(answers[1]["ok"], true);
    assert!(rt.state.passkey_prompt.is_none());
    assert!(
        backend.show("passkeys/webauthn.io/alice").is_err(),
        "nothing was saved"
    );
}

#[test]
fn the_inspector_shows_renames_and_deletes_passkeys_but_never_their_key() {
    let (_tmp, backend) = store();
    let mut rt = runtime(&backend);
    let mut browser = Browser::new();

    // Attach to the existing login this time.
    browser.send(&mut rt, create("alice", -7, &[]));
    tap(&mut rt, "passkey-target-0");
    let target = match &rt.state.passkey_prompt.as_ref().unwrap().kind {
        passgui::browser::requests::PromptKind::Create(np) => np.targets[np.selected].clone(),
        _ => panic!("a create prompt"),
    };
    assert_eq!(
        target,
        passgui::browser::requests::CreateTarget::Attach("websites/webauthn.io".into())
    );
    tap(&mut rt, "passkey-approve-btn");
    assert_eq!(browser.answer()["ok"], true);
    let stored = backend.show("websites/webauthn.io").unwrap();
    assert!(
        stored.starts_with("Hunter2!pw\nlogin: alice\n"),
        "the login is kept: {:?}",
        stored.as_str()
    );
    assert!(stored.contains("otpauth://totp/WebAuthn:alice"));
    let key_line = stored
        .lines()
        .find(|l| l.starts_with("passkeyKey: "))
        .unwrap()
        .to_owned();

    rt.update(|s, _| s.select_entry("websites/webauthn.io".into()));
    rt.frame(1.0);
    assert!(rt.find("passkey-card").is_some());
    let tree = rt.accessibility_json().to_string();
    assert!(tree.contains("Passkey for webauthn.io"));
    assert!(
        !tree.contains(&key_line["passkeyKey: ".len()..]),
        "the private key is never shown"
    );

    tap(&mut rt, "rename-passkey-btn");
    assert!(matches!(rt.state.modal, Some(ModalState::RenamePasskey(_))));
    rt.update(|s, _| {
        if let Some(ModalState::RenamePasskey(m)) = s.modal.as_mut() {
            m.name = TextEdit::new("alice@work");
        }
    });
    tap(&mut rt, "rename-passkey-confirm-btn");
    let stored = backend.show("websites/webauthn.io").unwrap();
    assert!(
        stored.contains("passkeyUserName: alice@work"),
        "{}",
        stored.as_str()
    );
    assert!(stored.contains("Hunter2!pw"));

    tap(&mut rt, "delete-passkey-btn");
    tap(&mut rt, "delete-passkey-confirm-btn");
    let stored = backend.show("websites/webauthn.io").unwrap();
    assert!(!stored.contains("passkey"), "{}", stored.as_str());
    assert!(
        stored.starts_with("Hunter2!pw\nlogin: alice\n"),
        "the login stays"
    );

    // A standalone passkey entry goes entirely.
    let bob = register(&mut rt, &mut browser, "bob", -7);
    assert_eq!(bob["ok"], true);
    rt.update(|s, _| s.select_entry("passkeys/webauthn.io/bob".into()));
    rt.frame(1.0);
    tap(&mut rt, "delete-passkey-btn");
    tap(&mut rt, "delete-passkey-confirm-btn");
    assert!(backend.show("passkeys/webauthn.io/bob").is_err());
}

#[test]
fn fills_only_logins_for_the_page() {
    let (_tmp, backend) = store();
    let mut rt = runtime(&backend);
    let mut browser = Browser::new();

    browser.send(&mut rt, json!({ "type": "status" }));
    let status = browser.answer();
    assert_eq!(status["vault"], true);
    assert_eq!(status["locked"], false);

    browser.send(
        &mut rt,
        json!({ "type": "list_logins", "url": "https://webauthn.io/register" }),
    );
    let list = browser.answer();
    assert_eq!(list["logins"][0]["path"], "websites/webauthn.io", "{list}");

    browser.send(
        &mut rt,
        json!({ "type": "fill", "url": "https://webauthn.io/login", "path": "websites/webauthn.io" }),
    );
    let fill = browser.answer();
    assert_eq!(fill["username"], "alice");
    assert_eq!(fill["password"], "Hunter2!pw");
    assert_eq!(fill["totp"].as_str().unwrap().len(), 6);

    // Now indexed: the list knows the username without decrypting again.
    browser.send(
        &mut rt,
        json!({ "type": "list_logins", "url": "https://webauthn.io/" }),
    );
    let indexed = browser.answer();
    assert_eq!(indexed["logins"][0]["username"], "alice");
    assert_eq!(indexed["logins"][0]["otp"], true, "{indexed}");

    browser.send(
        &mut rt,
        json!({ "type": "fill", "url": "https://evil.example/", "path": "websites/webauthn.io" }),
    );
    assert_eq!(browser.answer()["error"], "not_found");
    browser.send(
        &mut rt,
        json!({ "type": "list_logins", "url": "https://evil.example/" }),
    );
    assert_eq!(browser.answer()["logins"], json!([]));
}

#[test]
fn offers_logins_added_outside_passgui() {
    let (_tmp, backend) = store();
    let mut rt = runtime(&backend);
    let mut browser = Browser::new();

    // `pass insert` in a terminal while passGUI runs: no refresh in between.
    backend
        .insert_multiline("websites/localhost", "devpw\nlogin: dev\n", false)
        .unwrap();
    browser.send(
        &mut rt,
        json!({ "type": "list_logins", "url": "http://localhost:3000/login" }),
    );
    let list = browser.answer();
    assert_eq!(list["logins"][0]["path"], "websites/localhost", "{list}");

    browser.send(
        &mut rt,
        json!({ "type": "fill", "url": "http://localhost:3000/login", "path": "websites/localhost" }),
    );
    assert_eq!(browser.answer()["password"], "devpw");
}

#[test]
fn imports_passkeys_once_and_exports_them_privately() {
    let (tmp, backend) = store();
    let mut rt = runtime(&backend);
    // Index the login, so the import knows it's alice's.
    rt.update(|s, _| s.select_entry("websites/webauthn.io".into()));

    let new = |rp: &str, user: &str| {
        passgui::passkey::webauthn::make_credential(
            &passgui::passkey::webauthn::NewCredential {
                rp_id: rp,
                rp_name: None,
                user_handle: user.as_bytes(),
                user_name: Some(user),
                user_display_name: None,
                algorithms: &[-7],
                client_data_hash: &[0; 32],
                verification: passgui::passkey::webauthn::Verification {
                    user_verified: true,
                    backed_up: false,
                },
            },
            passgui::passkey::now_timestamp(),
        )
        .unwrap()
        .passkey
    };
    let (alice, carol) = (new("webauthn.io", "alice"), new("example.com", "carol"));
    let export = |p: &passgui::pass_format::PasskeyFields| {
        json!({
            "credentialId": format!("b64.{}", p.credential_id),
            "keyType": "public-key",
            "keyAlgorithm": "ECDSA",
            "keyCurve": "P-256",
            "keyValue": p.key.as_str(),
            "rpId": p.rp_id,
            "userHandle": p.user_handle,
            "userName": p.user_name,
            "counter": "0",
            "discoverable": "true"
        })
    };
    let file = tmp.path().join("bitwarden_export.json");
    std::fs::write(
        &file,
        json!({
            "encrypted": false,
            "items": [
                { "type": 1, "name": "WebAuthn", "login": { "username": "alice", "fido2Credentials": [export(&alice)] } },
                { "type": 1, "name": "Example", "login": { "uris": [{ "uri": "https://example.com" }], "fido2Credentials": [export(&carol)] } }
            ]
        })
        .to_string(),
    )
    .unwrap();

    rt.update(|s, _| s.open_import_file(&file));
    rt.frame(1.0);
    assert!(rt.find("import-passkeys-modal").is_some());
    tap(&mut rt, "import-passkeys-confirm-btn");
    assert!(rt.state.passkey_job.is_none());
    let login = backend.show("websites/webauthn.io").unwrap();
    assert!(
        login.contains(&format!("passkeyCredentialId: {}", alice.credential_id)),
        "attached: {}",
        login.as_str()
    );
    let carol_entry = backend.show("passkeys/example.com/carol").unwrap();
    assert!(carol_entry.contains("url: https://example.com"));

    // The same file again: nothing new.
    rt.update(|s, _| s.open_import_file(&file));
    match &rt.state.modal {
        Some(ModalState::ImportPasskeys(preview)) => assert_eq!(preview.importable(), 0),
        other => panic!("an import preview, not {other:?}"),
    }
    rt.frame(1.0);
    assert!(rt.find("import-passkeys-confirm-btn").is_none());

    // Export both to CXF, readable by the user only, and read it back.
    let dest = tmp.path().join("out.json");
    let paths = rt.state.passkey_paths();
    assert_eq!(paths.len(), 2, "{paths:?}");
    rt.update(|s, _| s.export_passkeys(dest.clone(), paths));
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&dest).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    let back = passgui::passkey::exchange::read(&std::fs::read(&dest).unwrap()).unwrap();
    assert_eq!(back.format, passgui::passkey::exchange::Format::Cxf);
    let mut ids: Vec<_> = back
        .found
        .iter()
        .map(|f| f.passkey.credential_id.clone())
        .collect();
    ids.sort();
    let mut want = vec![alice.credential_id.clone(), carol.credential_id.clone()];
    want.sort();
    assert_eq!(ids, want);

    // One passkey as a KeePassXC file.
    let single = tmp.path().join("carol.passkey");
    rt.update(|s, _| s.export_passkeys(single.clone(), vec!["passkeys/example.com/carol".into()]));
    let back = passgui::passkey::exchange::read(&std::fs::read(&single).unwrap()).unwrap();
    assert_eq!(back.format, passgui::passkey::exchange::Format::KeePassXc);
    assert_eq!(back.found[0].passkey.credential_id, carol.credential_id);
}

/// A dialog's key, and how to open it.
type Opener = (&'static str, fn(&mut AppState));

#[test]
fn the_prompt_and_passkey_dialogs_fit_the_smallest_window() {
    let (w, h) = MIN_WINDOW;
    let env = Env {
        system_dark: true,
        scale: 1.0,
    };
    let opens: [Opener; 6] = [
        ("rename-passkey-modal", |s| {
            s.modal = Some(ModalState::RenamePasskey(Box::new(
                passgui::app_state::RenamePasskeyModal {
                    path: "work/acme-cloud".into(),
                    name: TextEdit::new("demo@example.org"),
                },
            )))
        }),
        ("confirm-delete-passkey-modal", |s| {
            s.modal = Some(ModalState::ConfirmDeletePasskey {
                path: "work/acme-cloud".into(),
            })
        }),
        ("passkey-prompt", |s| {
            s.passkey_prompt = Some(passgui::browser::requests::PasskeyPrompt::demo_sign_in())
        }),
        ("passkey-prompt", |s| {
            s.passkey_prompt = Some(passgui::browser::requests::PasskeyPrompt::demo_create())
        }),
        ("import-passkeys-modal", |s| {
            s.modal = Some(ModalState::ImportPasskeys(Box::new(
                passgui::transfer::ImportPreview::demo(),
            )))
        }),
        ("export-passkeys-modal", |s| {
            s.modal = Some(ModalState::ExportPasskeys { single: None })
        }),
    ];
    for (key, open) in opens {
        let mut rt = Runtime::new(AppState::demo(true), view, (w, h), env);
        rt.update(|s, _| open(s));
        rt.frame(2.0);
        rt.frame(3.0);
        for k in [key.to_owned(), format!("{key}-x")] {
            let (r, _) = rt.presented(&k).unwrap_or_else(|| panic!("{k} drawn"));
            assert!(
                r[0] >= -0.5 && r[0] + r[2] <= w + 0.5 && r[1] >= -0.5 && r[1] + r[3] <= h + 0.5,
                "{k} {r:?} runs out of the {w}×{h} window"
            );
        }
    }
}
