#![forbid(unsafe_code)]
//! The browser's path into passGUI, all of it real but the browser: Native Messaging frames on
//! `passgui-native-host`'s stdin/stdout, the host relaying them over passGUI's Unix socket, and
//! passGUI answering from a real pass store, with the user's approval given in between.

use passgui::app_state::AppState;
use passgui::browser::ipc;
use passgui::browser::protocol::{Envelope, Outbox};
use passgui::passkey::{b64, unb64};
use passgui::vault::PassBackend;
use serde_json::{Value, json};
use std::io::Write;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;
use tempfile::TempDir;

fn store(root: &TempDir) -> PassBackend {
    let gnupg = root.path().join("gnupg");
    let store = root.path().join("store");
    std::fs::create_dir_all(&gnupg).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&gnupg, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let batch = "Key-Type: RSA\nKey-Length: 2048\nName-Real: PassGUI IPC Test\n\
                 Name-Email: ipc-test@example.invalid\nExpire-Date: 0\n%no-protection\n%commit\n";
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
            .args(["init", "ipc-test@example.invalid"])
            .output()
            .unwrap()
            .status
            .success()
    );
    let backend = PassBackend::new(store, Some(gnupg));
    backend
        .insert_multiline("example.com", "s3cret\nlogin: dana\n", false)
        .unwrap();
    backend
}

/// The browser: talks to the host as Chrome and Firefox do.
struct Host {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: ChildStdout,
}

impl Host {
    fn start(socket: &std::path::Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_passgui-native-host"))
            // As Chromium starts it: the extension's origin as the argument.
            .arg("chrome-extension://mbngcdnekchkpiaiogidiodpeaojfeep/")
            .env("PASSGUI_SOCKET", socket)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("start passgui-native-host");
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().unwrap();
        Self {
            child,
            stdin,
            stdout,
        }
    }

    fn send(&mut self, body: Value) {
        ipc::write_frame(
            self.stdin.as_mut().unwrap(),
            &serde_json::to_vec(&body).unwrap(),
        )
        .unwrap();
    }

    fn receive(&mut self) -> Value {
        let frame = ipc::read_frame(&mut self.stdout)
            .unwrap()
            .expect("a message from the host");
        serde_json::from_slice(&frame).unwrap()
    }

    /// The browser closes the port: the host ends.
    fn close(mut self) {
        drop(self.stdin.take());
        let status = self.child.wait().unwrap();
        assert!(status.success(), "host exited with {status}");
    }
}

/// passGUI's side: the requests its socket thread hands to the UI thread, which here is the
/// test's own.
struct App {
    state: AppState,
    inbox: Receiver<(Envelope, Outbox)>,
}

impl App {
    fn handle_next(&mut self) {
        let (envelope, out) = self
            .inbox
            .recv_timeout(Duration::from_secs(10))
            .expect("a request reached passGUI");
        self.state.handle_browser_request(envelope, out);
    }
}

#[test]
fn the_extension_reaches_passgui_through_the_native_host() {
    let root = TempDir::new().unwrap();
    let backend = store(&root);
    let socket = root.path().join("run").join("passgui.sock");
    let listener = ipc::listen(&socket).unwrap();
    let (tx, inbox) = mpsc::channel();
    ipc::serve(listener, move |envelope, out| {
        let _ = tx.send((envelope, out));
    });
    let mut app = App {
        state: AppState {
            passkey_touch_id: false,
            ..AppState::new(backend.clone(), None, None)
        },
        inbox,
    };
    let mut host = Host::start(&socket);

    host.send(json!({ "id": 1, "type": "hello" }));
    app.handle_next();
    let hello = host.receive();
    assert_eq!(hello["id"], 1);
    assert_eq!(hello["ok"], true);
    assert_eq!(hello["protocol"], 1);
    assert_eq!(hello["vault"], true);

    // Logins for the page, then a fill: the path names the site.
    host.send(json!({ "id": 2, "type": "list_logins", "url": "https://www.example.com/login" }));
    app.handle_next();
    assert_eq!(host.receive()["logins"][0]["path"], "example.com");
    host.send(json!({ "id": 3, "type": "fill", "url": "https://www.example.com/login", "path": "example.com" }));
    app.handle_next();
    let fill = host.receive();
    assert_eq!(
        (fill["username"].clone(), fill["password"].clone()),
        (json!("dana"), json!("s3cret"))
    );

    // A passkey: the browser waits while passGUI asks the user.
    let client_data = b64(br#"{"type":"webauthn.create","challenge":"Y2hhbGxlbmdl","origin":"https://example.com","crossOrigin":false}"#);
    host.send(json!({
        "id": 4,
        "type": "webauthn_create",
        "origin": "https://example.com",
        "clientDataJSON": client_data,
        "options": {
            "rp": { "name": "Example" },
            "user": { "id": b64(b"dana-id"), "name": "dana", "displayName": "Dana" },
            "pubKeyCredParams": [{ "type": "public-key", "alg": -8 }, { "type": "public-key", "alg": -7 }]
        }
    }));
    app.handle_next();
    assert!(app.state.passkey_prompt.is_some());
    app.state.approve_passkey();
    let created = host.receive();
    assert_eq!(created["id"], 4);
    assert_eq!(created["ok"], true, "{created}");
    assert_eq!(created["publicKeyAlgorithm"], -8, "the site's first choice");
    let id = created["credentialId"].as_str().unwrap().to_owned();

    // A sign-in the page then aborts: the cancel ends the prompt and answers both requests.
    let client_data = b64(br#"{"type":"webauthn.get","challenge":"YWdhaW4","origin":"https://example.com","crossOrigin":false}"#);
    host.send(json!({
        "id": 5,
        "type": "webauthn_get",
        "origin": "https://example.com",
        "clientDataJSON": client_data,
        "options": { "allowCredentials": [{ "type": "public-key", "id": id }] }
    }));
    app.handle_next();
    assert!(app.state.passkey_prompt.is_some());
    host.send(json!({ "id": 6, "type": "cancel", "target": 5 }));
    app.handle_next();
    let mut answers = [host.receive(), host.receive()];
    answers.sort_by_key(|a| a["id"].as_u64());
    assert_eq!(answers[0]["error"], "not_allowed");
    assert_eq!(answers[1]["ok"], true);

    // Signed in for real this time.
    host.send(json!({
        "id": 7,
        "type": "webauthn_get",
        "origin": "https://example.com",
        "clientDataJSON": client_data,
        "options": { "allowCredentials": [{ "type": "public-key", "id": id }] }
    }));
    app.handle_next();
    app.state.approve_passkey();
    let assertion = host.receive();
    assert_eq!(assertion["id"], 7);
    assert_eq!(assertion["credentialId"], id);
    assert_eq!(
        unb64(assertion["userHandle"].as_str().unwrap()).unwrap(),
        b"dana-id"
    );

    // Garbage gets an error, not silence.
    host.send(json!({ "id": 8, "type": "make_coffee" }));
    let bad = host.receive();
    assert_eq!(
        (bad["id"].clone(), bad["error"].clone()),
        (json!(8), json!("bad_request"))
    );

    host.close();
    assert!(
        backend
            .show("passkeys/example.com/dana")
            .unwrap()
            .contains("passkeyAlgorithm: Ed25519")
    );
}

#[test]
fn a_second_passgui_hands_over_to_the_first() {
    let root = TempDir::new().unwrap();
    let socket = root.path().join("passgui.sock");
    let listener = ipc::listen(&socket).unwrap();
    let (tx, inbox) = mpsc::channel::<(Envelope, Outbox)>();
    ipc::serve(listener, move |envelope, out| {
        let _ = tx.send((envelope, out));
    });
    // What a second launch does before opening a window of its own.
    let asker = std::thread::spawn({
        let socket = socket.clone();
        move || {
            ipc::request(
                &socket,
                &json!({ "id": 0, "type": "show" }),
                Duration::from_secs(5),
            )
        }
    });
    let (envelope, out) = inbox.recv_timeout(Duration::from_secs(5)).unwrap();
    let mut state = AppState::demo(true);
    state.handle_browser_request(envelope, out);
    assert!(state.wants_window, "the first instance shows its window");
    assert_eq!(asker.join().unwrap().unwrap()["ok"], true);
    assert!(ipc::listen(&socket).is_err(), "and keeps its socket");
}
