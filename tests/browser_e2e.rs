#![forbid(unsafe_code)]
//! The extension in real browsers. A page on `http://localhost` registers a passkey and signs
//! in with it through everything a user's request goes through: `webauthn-main.js` in the page,
//! `bridge.js`, the extension's background, `passgui-native-host` started by the browser, and
//! passGUI's socket. passGUI's side runs on the test thread and approves every prompt. In
//! Chromium, the extension also fills a login form, driven through the DevTools protocol.
//!
//! Opt-in, since each needs its browser: Chromium (Google Chrome ignores `--load-extension`), and
//! Firefox ESR, Developer Edition or Nightly (release Firefox refuses unsigned add-ons):
//!
//! ```bash
//! PASSGUI_CHROMIUM_E2E=/usr/bin/chromium PASSGUI_FIREFOX_E2E=/usr/bin/firefox-esr \
//!     cargo test --test browser_e2e -- --ignored
//! ```

use p256::ecdsa::signature::Verifier;
use p256::pkcs8::DecodePublicKey;
use passgui::app_state::AppState;
use passgui::browser::protocol::{Envelope, Outbox};
use passgui::browser::{hosts, ipc};
use passgui::passkey::{b64, unb64};
use passgui::vault::PassBackend;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tempfile::TempDir;

fn store(root: &Path) -> PassBackend {
    let gnupg = root.join("gnupg");
    let store = root.join("store");
    std::fs::create_dir_all(&gnupg).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&gnupg, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let batch = "Key-Type: RSA\nKey-Length: 2048\nName-Real: PassGUI Browser Test\n\
                 Name-Email: browser-test@example.invalid\nExpire-Date: 0\n%no-protection\n%commit\n";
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
            .args(["init", "browser-test@example.invalid"])
            .output()
            .unwrap()
            .status
            .success()
    );
    PassBackend::new(store, Some(gnupg))
}

/// The site: registers, signs in, and posts what the browser handed it to `/result`.
const PAGE: &str = r#"<!doctype html>
<meta charset="utf-8">
<title>passGUI browser test</title>
<script>
const bytes = (s) => new TextEncoder().encode(s);
const b64 = (buf) => btoa(String.fromCharCode(...new Uint8Array(buf)))
  .replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
const report = (o) => fetch("/result", { method: "POST", body: JSON.stringify(o) });
// A browser may show its first page before it has loaded the extension: until the extension
// has wrapped navigator.credentials, look again.
const ready = !CredentialsContainer.prototype.create.toString().includes("[native code]");
if (!ready) setTimeout(() => location.reload(), 250);
else (async () => {
  try {
    const created = await navigator.credentials.create({ publicKey: {
      rp: { name: "Browser test" },
      user: { id: bytes("erin-id"), name: "erin", displayName: "Erin" },
      challenge: bytes("create-challenge"),
      pubKeyCredParams: [{ type: "public-key", alg: -7 }],
    } });
    const got = await navigator.credentials.get({ publicKey: {
      challenge: bytes("get-challenge"),
      allowCredentials: [{ type: "public-key", id: created.rawId }],
    } });
    const r = created.response;
    await report({
      ok: true,
      isPublicKeyCredential: created instanceof PublicKeyCredential,
      type: created.type,
      id: created.id,
      rawId: b64(created.rawId),
      clientDataJSON: b64(r.clientDataJSON),
      attestationObject: b64(r.attestationObject),
      publicKey: b64(r.getPublicKey()),
      publicKeyAlgorithm: r.getPublicKeyAlgorithm(),
      json: created.toJSON(),
      get: {
        id: got.id,
        clientDataJSON: b64(got.response.clientDataJSON),
        authenticatorData: b64(got.response.authenticatorData),
        signature: b64(got.response.signature),
        userHandle: b64(got.response.userHandle),
      },
    });
  } catch (e) {
    await report({ ok: false, name: e.name, message: e.message });
  }
})();
</script>
"#;

/// A sign-in form, with a field for the one-time code.
const LOGIN_PAGE: &str = r#"<!doctype html>
<meta charset="utf-8">
<title>passGUI fill test</title>
<form>
  <input name="username" autocomplete="username">
  <input name="password" type="password" autocomplete="current-password">
  <input name="code" autocomplete="one-time-code" inputmode="numeric">
</form>
"#;

/// Serves [`PAGE`] at `/` and [`LOGIN_PAGE`] at `/login`, and hands each `/result` body to
/// `results`.
fn serve_site(results: Sender<Value>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let results = results.clone();
            std::thread::spawn(move || answer_http(stream, &results));
        }
    });
    port
}

fn answer_http(mut stream: TcpStream, results: &Sender<Value>) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() {
        return;
    }
    let mut length = 0;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
            break;
        }
        if let Some((name, value)) = header.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap_or(0);
        }
    }
    let (status, body) = if request_line.starts_with("POST /result") {
        let mut buf = vec![0; length];
        reader.read_exact(&mut buf).unwrap();
        let _ = results.send(serde_json::from_slice(&buf).unwrap());
        ("204 No Content", "")
    } else if request_line.starts_with("GET / ") {
        ("200 OK", PAGE)
    } else if request_line.starts_with("GET /login ") {
        ("200 OK", LOGIN_PAGE)
    } else {
        ("404 Not Found", "")
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

/// The extension as `build-extension.sh` lays it out for one browser, without the icons it
/// renders, its manifest changed by `tweak`.
fn unpacked_extension(dir: &Path, manifest_file: &str, tweak: &dyn Fn(&mut Value)) {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("extension");
    for sub in ["content", "popup"] {
        std::fs::create_dir_all(dir.join(sub)).unwrap();
        for file in std::fs::read_dir(src.join(sub)).unwrap() {
            let file = file.unwrap().path();
            std::fs::copy(&file, dir.join(sub).join(file.file_name().unwrap())).unwrap();
        }
    }
    std::fs::copy(src.join("background.js"), dir.join("background.js")).unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&std::fs::read(src.join(manifest_file)).unwrap()).unwrap();
    manifest.as_object_mut().unwrap().remove("icons");
    manifest["action"]
        .as_object_mut()
        .unwrap()
        .remove("default_icon");
    tweak(&mut manifest);
    std::fs::write(dir.join("manifest.json"), manifest.to_string()).unwrap();
}

enum Browser {
    Chromium,
    Firefox,
}

/// `program`, a `browser`, with the extension (its manifest changed by `tweak`) loaded and
/// allowed to start `passgui-native-host`, which finds passGUI at `socket`. Everything it writes
/// stays under `root`.
fn browser_command(
    browser: &Browser,
    program: &str,
    root: &Path,
    socket: &Path,
    tweak: &dyn Fn(&mut Value),
) -> Command {
    let home = root.join("home");
    let profile = root.join("profile");
    let extension = root.join("extension");
    let host = Path::new(env!("CARGO_BIN_EXE_passgui-native-host"));
    let host_dirs = match browser {
        // Chromium reads the profile's folder when given one, `~/.config/chromium`'s otherwise.
        Browser::Chromium => vec![
            profile.join("NativeMessagingHosts"),
            home.join(".config/chromium/NativeMessagingHosts"),
        ],
        Browser::Firefox => vec![home.join(".mozilla/native-messaging-hosts")],
    };
    let host_manifest = hosts::manifest(host, matches!(browser, Browser::Firefox));
    for dir in host_dirs {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(format!("{}.json", hosts::HOST_NAME)),
            &host_manifest,
        )
        .unwrap();
    }
    let mut command = Command::new(program);
    match browser {
        Browser::Chromium => {
            unpacked_extension(&extension, "manifest.chromium.json", tweak);
            command
                .args([
                    "--headless=new",
                    "--no-sandbox",
                    "--no-first-run",
                    "--no-default-browser-check",
                    "--disable-gpu",
                    "--disable-dev-shm-usage",
                ])
                .arg(format!("--user-data-dir={}", profile.display()))
                .arg(format!(
                    "--disable-extensions-except={}",
                    extension.display()
                ))
                .arg(format!("--load-extension={}", extension.display()));
        }
        Browser::Firefox => {
            unpacked_extension(&extension, "manifest.firefox.json", tweak);
            // A profile that loads the unpacked add-on, unsigned, enabled, with its site access.
            let extensions = profile.join("extensions");
            std::fs::create_dir_all(&extensions).unwrap();
            std::fs::write(
                extensions.join(hosts::FIREFOX_EXTENSION_ID),
                extension.to_str().unwrap(),
            )
            .unwrap();
            std::fs::write(
                profile.join("user.js"),
                "user_pref(\"xpinstall.signatures.required\", false);\n\
                 user_pref(\"extensions.autoDisableScopes\", 0);\n\
                 user_pref(\"extensions.enabledScopes\", 15);\n\
                 user_pref(\"extensions.originControls.grantByDefault\", true);\n\
                 user_pref(\"browser.shell.checkDefaultBrowser\", false);\n\
                 user_pref(\"datareporting.policy.dataSubmissionEnabled\", false);\n\
                 user_pref(\"toolkit.telemetry.reportingpolicy.firstRun\", false);\n\
                 user_pref(\"browser.startup.homepage_override.mstone\", \"ignore\");\n",
            )
            .unwrap();
            command
                .args(["--headless", "--no-remote", "--profile"])
                .arg(&profile);
        }
    }
    command
        .env("HOME", &home)
        .env("PASSGUI_SOCKET", socket)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

/// passGUI's socket under `root`, and the requests that reach it.
fn listen(root: &Path) -> (PathBuf, Receiver<(Envelope, Outbox)>) {
    let socket = root.join("run").join("passgui.sock");
    let listener = ipc::listen(&socket).unwrap();
    let (tx, inbox) = mpsc::channel();
    ipc::serve(listener, move |envelope, out| {
        let _ = tx.send((envelope, out));
    });
    (socket, inbox)
}

#[test]
#[ignore = "needs Chromium: set PASSGUI_CHROMIUM_E2E to its path"]
fn chromium_registers_and_signs_in_through_the_extension() {
    if let Ok(program) = std::env::var("PASSGUI_CHROMIUM_E2E") {
        registers_and_signs_in(Browser::Chromium, &program);
    }
}

#[test]
#[ignore = "needs Firefox ESR, Developer Edition or Nightly: set PASSGUI_FIREFOX_E2E to its path"]
fn firefox_registers_and_signs_in_through_the_extension() {
    if let Ok(program) = std::env::var("PASSGUI_FIREFOX_E2E") {
        registers_and_signs_in(Browser::Firefox, &program);
    }
}

fn registers_and_signs_in(browser: Browser, program: &str) {
    let root = TempDir::new().unwrap();
    let backend = store(root.path());

    // passGUI, listening where the native host will look for it.
    let (socket, inbox) = listen(root.path());
    let mut state = AppState::new(backend.clone(), None, None);
    state.passkey_touch_id = false;

    let (results_tx, results) = mpsc::channel();
    let port = serve_site(results_tx);
    let origin = format!("http://localhost:{port}");
    let mut browser = browser_command(&browser, program, root.path(), &socket, &|_| {})
        .arg(format!("{origin}/"))
        .spawn()
        .expect("start the browser");

    // passGUI's UI thread: answer the browser, approving each prompt as the user would.
    let deadline = Instant::now() + Duration::from_secs(90);
    let mut prompts = 0;
    let result = loop {
        if let Ok(result) = results.try_recv() {
            break result;
        }
        assert!(Instant::now() < deadline, "the page never reported back");
        if let Ok((envelope, out)) = inbox.recv_timeout(Duration::from_millis(100)) {
            state.handle_browser_request(envelope, out);
            if state.passkey_prompt.is_some() {
                prompts += 1;
                state.approve_passkey();
            }
        }
    };
    let _ = browser.kill();
    let _ = browser.wait();

    assert_eq!(result["ok"], true, "the page got {result}");
    assert_eq!(prompts, 2, "one approval to register, one to sign in");
    assert_eq!(result["isPublicKeyCredential"], true);
    assert_eq!(result["type"], "public-key");
    assert_eq!(result["id"], result["rawId"]);
    assert_eq!(result["json"]["id"], result["id"]);
    assert_eq!(result["publicKeyAlgorithm"], -7);

    // What the site checks on registration: its challenge, its origin, from passGUI.
    let client_data: Value =
        serde_json::from_slice(&unb64(result["clientDataJSON"].as_str().unwrap()).unwrap())
            .unwrap();
    assert_eq!(client_data["type"], "webauthn.create");
    assert_eq!(client_data["challenge"], b64(b"create-challenge"));
    assert_eq!(client_data["origin"], origin.as_str());

    // And on sign-in: the same credential, signed over its challenge, for the same user.
    let get = &result["get"];
    assert_eq!(get["id"], result["id"]);
    let client_data_get = unb64(get["clientDataJSON"].as_str().unwrap()).unwrap();
    let parsed: Value = serde_json::from_slice(&client_data_get).unwrap();
    assert_eq!(parsed["type"], "webauthn.get");
    assert_eq!(parsed["challenge"], b64(b"get-challenge"));
    assert_eq!(
        unb64(get["userHandle"].as_str().unwrap()).unwrap(),
        b"erin-id"
    );
    let mut signed = unb64(get["authenticatorData"].as_str().unwrap()).unwrap();
    assert_eq!(signed[..32], Sha256::digest(b"localhost")[..], "rpIdHash");
    assert_eq!(signed[32] & 0x05, 0x05, "user present and verified");
    signed.extend_from_slice(&Sha256::digest(&client_data_get));
    let key = unb64(result["publicKey"].as_str().unwrap()).unwrap();
    let key = p256::ecdsa::VerifyingKey::from_public_key_der(&key).unwrap();
    let signature = unb64(get["signature"].as_str().unwrap()).unwrap();
    let signature = p256::ecdsa::DerSignature::from_bytes(&signature).unwrap();
    assert!(
        key.verify(&signed, &signature).is_ok(),
        "the site accepts the signature"
    );

    // The passkey is an ordinary pass entry.
    let entry = backend.show("passkeys/localhost/erin").unwrap();
    assert!(entry.contains("passkeyRpId: localhost"));
    assert!(entry.contains(&format!(
        "passkeyCredentialId: {}",
        result["id"].as_str().unwrap()
    )));
}

/// Chrome's DevTools protocol over a WebSocket, just enough to run JavaScript in the extension and
/// the page.
struct DevTools {
    stream: TcpStream,
    next_id: u64,
}

impl DevTools {
    /// The browser started with `--remote-debugging-port=0` and `--user-data-dir=profile`.
    fn connect(profile: &Path) -> Self {
        let deadline = Instant::now() + Duration::from_secs(30);
        let active = loop {
            // "<port>\n<path>" once the browser listens.
            if let Ok(text) = std::fs::read_to_string(profile.join("DevToolsActivePort"))
                && text.lines().count() >= 2
            {
                break text;
            }
            assert!(Instant::now() < deadline, "DevTools never started");
            std::thread::sleep(Duration::from_millis(100));
        };
        let mut lines = active.lines();
        let port: u16 = lines.next().unwrap().trim().parse().unwrap();
        let path = lines.next().unwrap().trim();
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(
            stream,
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\n\
             Connection: Upgrade\r\nSec-WebSocket-Key: cGFzc0dVSSBEZXZUb29scw==\r\n\
             Sec-WebSocket-Version: 13\r\n\r\n"
        )
        .unwrap();
        let mut response = Vec::new();
        let mut byte = [0];
        while !response.ends_with(b"\r\n\r\n") {
            stream.read_exact(&mut byte).unwrap();
            response.push(byte[0]);
        }
        assert!(
            response.starts_with(b"HTTP/1.1 101"),
            "{}",
            String::from_utf8_lossy(&response)
        );
        stream
            .set_read_timeout(Some(Duration::from_secs(60)))
            .unwrap();
        Self { stream, next_id: 0 }
    }

    fn send(&mut self, text: &str) {
        // A client's frames are masked; the mask can be anything.
        let mask = [0x70, 0x61, 0x73, 0x73];
        let payload = text.as_bytes();
        let mut frame = vec![0x81];
        match payload.len() {
            n if n < 126 => frame.push(0x80 | n as u8),
            n if n <= 0xffff => {
                frame.push(0x80 | 126);
                frame.extend((n as u16).to_be_bytes());
            }
            n => {
                frame.push(0x80 | 127);
                frame.extend((n as u64).to_be_bytes());
            }
        }
        frame.extend(mask);
        frame.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        self.stream.write_all(&frame).unwrap();
    }

    fn receive(&mut self) -> Value {
        let mut message = Vec::new();
        loop {
            let mut head = [0; 2];
            self.stream.read_exact(&mut head).unwrap();
            let len = match head[1] & 0x7f {
                126 => {
                    let mut n = [0; 2];
                    self.stream.read_exact(&mut n).unwrap();
                    u16::from_be_bytes(n) as usize
                }
                127 => {
                    let mut n = [0; 8];
                    self.stream.read_exact(&mut n).unwrap();
                    u64::from_be_bytes(n) as usize
                }
                n => n as usize,
            };
            let mut payload = vec![0; len];
            self.stream.read_exact(&mut payload).unwrap();
            if head[0] & 0x0f == 0x9 {
                continue; // a ping
            }
            message.extend(payload);
            if head[0] & 0x80 != 0 {
                return serde_json::from_slice(&message).unwrap();
            }
        }
    }

    /// Calls `method`, in the target attached as `session` if any, and returns its result.
    fn call(&mut self, session: Option<&str>, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        let mut message = json!({ "id": id, "method": method, "params": params });
        if let Some(session) = session {
            message["sessionId"] = json!(session);
        }
        self.send(&message.to_string());
        loop {
            let answer = self.receive();
            if answer["id"] == id {
                assert!(answer.get("error").is_none(), "{method}: {answer}");
                return answer["result"].clone();
            }
            assert!(
                !(answer["method"] == "Target.detachedFromTarget"
                    && session.is_some_and(|s| answer["params"]["sessionId"] == s)),
                "{method}: the target went away: {answer}"
            );
        }
    }

    fn attach(&mut self, target_id: &str) -> String {
        let attached = self.call(
            None,
            "Target.attachToTarget",
            json!({ "targetId": target_id, "flatten": true }),
        );
        attached["sessionId"].as_str().unwrap().to_owned()
    }

    /// Runs `expression` (awaited if it is a promise) where `session` is attached.
    fn evaluate(&mut self, session: &str, expression: &str) -> Value {
        let result = self.call(
            Some(session),
            "Runtime.evaluate",
            json!({ "expression": expression, "awaitPromise": true, "returnByValue": true }),
        );
        assert!(
            result.get("exceptionDetails").is_none(),
            "{expression}: {result}"
        );
        result["result"]["value"].clone()
    }
}

/// What the popup does when you press Fill on the first login it lists for the page at `url`,
/// then what the page's fields hold. `step` says how far it got.
fn fill_from_the_extension(profile: &Path, url: &str, step: &Mutex<&'static str>) -> Value {
    let set = |s| *step.lock().unwrap() = s;
    set("connecting to DevTools");
    let mut devtools = DevTools::connect(profile);
    set("waiting for the extension and the page");
    let extension = format!("chrome-extension://{}/", hosts::CHROMIUM_EXTENSION_ID);
    let deadline = Instant::now() + Duration::from_secs(30);
    let (worker, page) = loop {
        let targets = devtools.call(None, "Target.getTargets", json!({}));
        let find = |kind: &str, prefix: &str| {
            targets["targetInfos"]
                .as_array()
                .unwrap()
                .iter()
                .find(|t| t["type"] == kind && t["url"].as_str().unwrap_or("").starts_with(prefix))
                .map(|t| t["targetId"].as_str().unwrap().to_owned())
        };
        if let (Some(worker), Some(page)) = (find("service_worker", &extension), find("page", url))
        {
            break (worker, page);
        }
        assert!(
            Instant::now() < deadline,
            "no extension or page in {targets}"
        );
        std::thread::sleep(Duration::from_millis(200));
    };
    set("waiting for the page to load");
    let page = devtools.attach(&page);
    devtools.evaluate(
        &page,
        "new Promise((done) => document.readyState === 'complete' ? done() : addEventListener('load', done))",
    );
    set("waiting for the extension's background to run");
    let worker = devtools.attach(&worker);
    // The worker's target shows up before background.js has run.
    let deadline = Instant::now() + Duration::from_secs(30);
    while devtools.evaluate(&worker, "typeof popupRequest === 'function'") != json!(true) {
        assert!(Instant::now() < deadline, "background.js never ran");
        std::thread::sleep(Duration::from_millis(100));
    }
    set("finding the tab");
    let tab = devtools.evaluate(
        &worker,
        &format!("api.tabs.query({{ url: {url:?} }}).then(([tab]) => tab.id)"),
    );
    set("listing logins");
    let logins = devtools.evaluate(
        &worker,
        &format!("popupRequest({{ op: 'logins', tabId: {tab} }})"),
    );
    set("filling");
    let path = logins["logins"][0]["path"].clone();
    let fill = devtools.evaluate(
        &worker,
        &format!("popupRequest({{ op: 'fill', tabId: {tab}, path: {path} }})"),
    );
    let popup = json!({ "logins": logins, "fill": fill });
    set("reading the page's fields");
    let fields = devtools.evaluate(
        &page,
        "Array.from(document.querySelectorAll('input'), (input) => input.value)",
    );
    json!({ "popup": popup, "fields": fields })
}

#[test]
#[ignore = "needs Chromium: set PASSGUI_CHROMIUM_E2E to its path"]
fn chromium_fills_a_login_from_the_extension() {
    let Ok(program) = std::env::var("PASSGUI_CHROMIUM_E2E") else {
        return;
    };
    let root = TempDir::new().unwrap();
    let backend = store(root.path());
    backend
        .insert_multiline(
            "websites/erin",
            "Hunter2!pw\nlogin: erin\nurl: http://localhost/login\n\
             otpauth://totp/Test:erin?secret=JBSWY3DPEHPK3PXP\n",
            false,
        )
        .unwrap();
    let (socket, inbox) = listen(root.path());
    let mut state = AppState::new(backend, None, None);
    // Opened once in passGUI, so the site index knows the entry's URL; its path doesn't say.
    state.select_entry("websites/erin".into());

    let (results_tx, _results) = mpsc::channel();
    let port = serve_site(results_tx);
    let url = format!("http://localhost:{port}/login");
    let mut browser = browser_command(
        &Browser::Chromium,
        &program,
        root.path(),
        &socket,
        &|manifest| {
            // Opening the popup grants `activeTab`: the tab's address, and the right to add
            // bridge.js to it. No click opens the popup here, so this copy has that access to
            // localhost.
            manifest["host_permissions"] = json!(["http://localhost/*"]);
            // As in a tab that was open before the extension was installed: no bridge.js until
            // Fill adds it.
            manifest["content_scripts"]
                .as_array_mut()
                .unwrap()
                .retain(|script| script["js"] != json!(["content/bridge.js"]));
        },
    )
    .arg("--remote-debugging-port=0")
    .arg(&url)
    .spawn()
    .expect("start Chromium");
    let profile = root.path().join("profile");
    let (done_tx, done) = mpsc::channel();
    let step = Arc::new(Mutex::new("starting"));
    std::thread::spawn({
        let step = step.clone();
        move || {
            let _ = done_tx.send(fill_from_the_extension(&profile, &url, &step));
        }
    });

    // passGUI's UI thread answers while the extension asks.
    let deadline = Instant::now() + Duration::from_secs(90);
    let outcome = loop {
        match done.try_recv() {
            Ok(outcome) => break outcome,
            Err(mpsc::TryRecvError::Disconnected) => panic!("driving the extension failed"),
            Err(mpsc::TryRecvError::Empty) => {}
        }
        assert!(
            Instant::now() < deadline,
            "the fill never finished: stuck {}",
            step.lock().unwrap()
        );
        if let Ok((envelope, out)) = inbox.recv_timeout(Duration::from_millis(100)) {
            state.handle_browser_request(envelope, out);
        }
    };
    let _ = browser.kill();
    let _ = browser.wait();

    let popup = &outcome["popup"];
    assert_eq!(
        popup["logins"]["logins"][0]["path"], "websites/erin",
        "{outcome}"
    );
    assert_eq!(popup["fill"]["ok"], true, "{outcome}");
    assert_eq!(
        popup["fill"]["filled"],
        json!(["username", "password", "totp"])
    );
    let fields = outcome["fields"].as_array().unwrap();
    assert_eq!(fields[0], "erin");
    assert_eq!(fields[1], "Hunter2!pw");
    let code = fields[2].as_str().unwrap();
    assert!(
        code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()),
        "a one-time code, not {code:?}"
    );
}
