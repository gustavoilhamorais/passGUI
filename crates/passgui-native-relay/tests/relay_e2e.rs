#![forbid(unsafe_code)]

use serde_json::{Value, json};
use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

fn unique_tempdir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "passgui-relay-e2e-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_frame(w: &mut impl Write, body: &[u8]) {
    let len = u32::try_from(body.len()).unwrap();
    w.write_all(&len.to_ne_bytes()).unwrap();
    w.write_all(body).unwrap();
    w.flush().unwrap();
}

fn read_frame(r: &mut impl Read) -> Value {
    let mut len = [0u8; 4];
    r.read_exact(&mut len).unwrap();
    let len = u32::from_ne_bytes(len) as usize;
    let mut body = vec![0u8; len];
    r.read_exact(&mut body).unwrap();
    serde_json::from_slice(&body).unwrap()
}

#[test]
fn check_flag_exits_zero() {
    let status = Command::new(env!("CARGO_BIN_EXE_passgui-native-relay"))
        .arg("--check")
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
fn relays_frames_to_private_socket() {
    let root = unique_tempdir("relay");
    let run = root.join("run");
    fs::create_dir(&run).unwrap();
    fs::set_permissions(&run, fs::Permissions::from_mode(0o700)).unwrap();
    let sock = run.join("passgui.sock");
    let listener = UnixListener::bind(&sock).unwrap();

    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let req = read_frame(&mut stream);
        assert_eq!(req, json!({ "id": 1, "type": "hello" }));
        let resp = serde_json::to_vec(&json!({ "id": 1, "ok": true, "protocol": 1 })).unwrap();
        write_frame(&mut stream, &resp);
    });

    let mut child = Command::new(env!("CARGO_BIN_EXE_passgui-native-relay"))
        .arg("chrome-extension://mbngcdnekchkpiaiogidiodpeaojfeep/")
        .env("PASSGUI_SOCKET", &sock)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();

    let mut stdin = child.stdin.take().unwrap();
    let req = serde_json::to_vec(&json!({ "id": 1, "type": "hello" })).unwrap();
    write_frame(&mut stdin, &req);

    let mut stdout = child.stdout.take().unwrap();
    let resp = read_frame(&mut stdout);
    assert_eq!(resp, json!({ "id": 1, "ok": true, "protocol": 1 }));
    drop(stdin);
    assert!(child.wait().unwrap().success());
    server.join().unwrap();
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn returns_unavailable_without_spawning_when_socket_is_missing() {
    let root = unique_tempdir("missing");
    let missing_sock = root.join("no-such-dir").join("passgui.sock");

    let mut child = Command::new(env!("CARGO_BIN_EXE_passgui-native-relay"))
        .env("PASSGUI_SOCKET", &missing_sock)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();

    {
        let mut stdin = child.stdin.take().unwrap();
        let req = serde_json::to_vec(&json!({ "id": 7, "type": "status" })).unwrap();
        write_frame(&mut stdin, &req);
    }

    let mut stdout = child.stdout.take().unwrap();
    let resp = read_frame(&mut stdout);
    assert_eq!(resp["id"], 7);
    assert_eq!(resp["ok"], false);
    assert_eq!(resp["error"], "unavailable");
    assert!(child.wait().unwrap().success());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn refuses_socket_in_world_readable_directory() {
    let root = unique_tempdir("insecure");
    let run = root.join("run");
    fs::create_dir(&run).unwrap();
    fs::set_permissions(&run, fs::Permissions::from_mode(0o755)).unwrap();
    let sock = run.join("passgui.sock");
    let _listener = UnixListener::bind(&sock).unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_passgui-native-relay"))
        .env("PASSGUI_SOCKET", &sock)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();

    {
        let mut stdin = child.stdin.take().unwrap();
        let req = serde_json::to_vec(&json!({ "id": 9, "type": "status" })).unwrap();
        write_frame(&mut stdin, &req);
    }

    let mut stdout = child.stdout.take().unwrap();
    let resp = read_frame(&mut stdout);
    assert_eq!(resp["id"], 9);
    assert_eq!(resp["ok"], false);
    assert_eq!(resp["error"], "unavailable");
    assert!(child.wait().unwrap().success());
    let _ = fs::remove_dir_all(&root);
}
