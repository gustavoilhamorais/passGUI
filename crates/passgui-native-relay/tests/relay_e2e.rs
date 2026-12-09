#![forbid(unsafe_code)]

use serde_json::{Value, json};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::process::{Command, Stdio};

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
    let root = tempfile::tempdir().unwrap();
    let run = root.path().join("run");
    fs::create_dir(&run).unwrap();
    fs::set_permissions(&run, fs::Permissions::from_mode(0o700)).unwrap();
    let sock = run.join("passgui.sock");
    let listener = UnixListener::bind(&sock).unwrap();

    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let req: Value =
            serde_json::from_slice(&passgui_ipc::read_frame(&mut stream).unwrap().unwrap())
                .unwrap();
        assert_eq!(req, json!({ "id": 1, "type": "hello" }));
        let resp = serde_json::to_vec(&json!({ "id": 1, "ok": true, "protocol": 1 })).unwrap();
        passgui_ipc::write_frame(&mut stream, &resp).unwrap();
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
    passgui_ipc::write_frame(&mut stdin, &req).unwrap();

    let mut stdout = child.stdout.take().unwrap();
    let resp: Value =
        serde_json::from_slice(&passgui_ipc::read_frame(&mut stdout).unwrap().unwrap()).unwrap();
    assert_eq!(resp, json!({ "id": 1, "ok": true, "protocol": 1 }));
    drop(stdin);
    assert!(child.wait().unwrap().success());
    server.join().unwrap();
}

#[test]
fn returns_unavailable_without_spawning_when_socket_is_missing() {
    let root = tempfile::tempdir().unwrap();
    let missing_sock = root.path().join("no-such-dir").join("passgui.sock");

    let mut child = Command::new(env!("CARGO_BIN_EXE_passgui-native-relay"))
        .env("PASSGUI_SOCKET", &missing_sock)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();

    {
        let mut stdin = child.stdin.take().unwrap();
        let req = serde_json::to_vec(&json!({ "id": 7, "type": "status" })).unwrap();
        passgui_ipc::write_frame(&mut stdin, &req).unwrap();
    }

    let mut stdout = child.stdout.take().unwrap();
    let resp: Value =
        serde_json::from_slice(&passgui_ipc::read_frame(&mut stdout).unwrap().unwrap()).unwrap();
    assert_eq!(resp["id"], 7);
    assert_eq!(resp["ok"], false);
    assert_eq!(resp["error"], "unavailable");
    assert!(child.wait().unwrap().success());
}

#[test]
fn refuses_socket_in_world_readable_directory() {
    let root = tempfile::tempdir().unwrap();
    let run = root.path().join("run");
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
        passgui_ipc::write_frame(&mut stdin, &req).unwrap();
    }

    let mut stdout = child.stdout.take().unwrap();
    let resp: Value =
        serde_json::from_slice(&passgui_ipc::read_frame(&mut stdout).unwrap().unwrap()).unwrap();
    assert_eq!(resp["id"], 9);
    assert_eq!(resp["ok"], false);
    assert_eq!(resp["error"], "unavailable");
    assert!(
        resp["message"]
            .as_str()
            .is_some_and(|m| m.contains("private")),
        "expected privacy refusal message, got {resp}"
    );
    assert!(child.wait().unwrap().success());
}
