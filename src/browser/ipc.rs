//! The Unix socket a running passGUI listens on. `passgui-native-host` connects to it for each
//! browser that opens the extension's port, and a second `passgui` launch uses it to show the
//! first one's window instead of starting another.
//!
//! Messages are framed as Native Messaging frames are: a 32-bit length in native byte order,
//! then that many bytes of UTF-8 JSON. The host relays them unchanged in both directions.
//!
//! The socket lives in a directory only the user can enter (0700), which is what limits who can
//! connect: any process of the user's could already run `pass show` while gpg-agent is
//! unlocked, so the socket adds no reach, and every passkey use still waits for a click in
//! passGUI.

use super::protocol::{Envelope, Outbox, code};
pub use passgui_ipc::{MAX_FRAME, connect, own_uid, read_frame, socket_path, write_frame};
use serde_json::{Value, json};
use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

/// Makes the socket's directory, or checks the one there: it must be the user's and closed to
/// everyone else, or a local attacker could have planted it.
fn prepare_dir(dir: &Path) -> io::Result<()> {
    match fs::DirBuilder::new()
        .recursive(false)
        .mode(0o700)
        .create(dir)
    {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if let Some(parent) = dir.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::DirBuilder::new().mode(0o700).create(dir)?;
        }
        Err(e) => return Err(e),
    }
    let meta = fs::symlink_metadata(dir)?;
    let home_uid = own_uid()?;
    if !meta.is_dir() || meta.uid() != home_uid {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{} isn't a directory of yours", dir.display()),
        ));
    }
    if meta.mode() & 0o077 != 0 {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Binds the socket at `path`. Fails with `AddrInUse` while another passGUI answers on it; a
/// socket left behind by one that crashed is replaced.
pub fn listen(path: &Path) -> io::Result<UnixListener> {
    if let Some(dir) = path.parent() {
        prepare_dir(dir)?;
    }
    if path.exists() {
        if UnixStream::connect(path).is_ok() {
            return Err(io::Error::new(
                io::ErrorKind::AddrInUse,
                "another passGUI is running",
            ));
        }
        fs::remove_file(path)?;
    }
    let listener = UnixListener::bind(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

/// Accepts connections on a thread of its own and hands every request to `dispatch` with the
/// connection's [`Outbox`]; responses go out in the order they're answered.
pub fn serve<D>(listener: UnixListener, dispatch: D)
where
    D: Fn(Envelope, Outbox) + Send + Sync + Clone + 'static,
{
    static NEXT_CONN: AtomicU64 = AtomicU64::new(1);
    let _ = thread::Builder::new()
        .name("passgui-ipc".into())
        .spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let dispatch = dispatch.clone();
                let conn = NEXT_CONN.fetch_add(1, Ordering::Relaxed);
                let _ = thread::Builder::new()
                    .name(format!("passgui-ipc-{conn}"))
                    .spawn(move || connection(stream, conn, dispatch));
            }
        });
}

fn connection<D: Fn(Envelope, Outbox)>(mut stream: UnixStream, conn: u64, dispatch: D) {
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let (tx, rx) = mpsc::channel::<Value>();
    let _ = thread::Builder::new()
        .name(format!("passgui-ipc-{conn}-out"))
        .spawn(move || {
            for body in rx {
                let Ok(bytes) = serde_json::to_vec(&body) else {
                    continue;
                };
                if write_frame(&mut writer, &bytes).is_err() {
                    break;
                }
            }
        });
    while let Ok(Some(frame)) = read_frame(&mut stream) {
        match serde_json::from_slice::<Envelope>(&frame) {
            Ok(envelope) => dispatch(
                envelope,
                Outbox {
                    conn,
                    tx: tx.clone(),
                },
            ),
            Err(e) => {
                let id = serde_json::from_slice::<Value>(&frame)
                    .ok()
                    .and_then(|v| v.get("id").cloned())
                    .unwrap_or(Value::Null);
                let _ = tx.send(json!({
                    "id": id,
                    "ok": false,
                    "error": code::BAD_REQUEST,
                    "message": e.to_string(),
                }));
            }
        }
    }
    let _ = stream.shutdown(std::net::Shutdown::Read);
}

/// Sends one request to the passGUI listening at `path` and waits up to `timeout` for its
/// answer. `None` when nobody answers.
pub fn request(path: &Path, body: &Value, timeout: Duration) -> Option<Value> {
    let mut stream = connect(path).ok()?;
    stream.set_read_timeout(Some(timeout)).ok()?;
    stream.set_write_timeout(Some(timeout)).ok()?;
    write_frame(&mut stream, &serde_json::to_vec(body).ok()?).ok()?;
    let frame = read_frame(&mut stream).ok()??;
    serde_json::from_slice(&frame).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn frames_round_trip_and_oversized_ones_are_refused() {
        let mut buf = Vec::new();
        write_frame(&mut buf, b"{\"id\":1}").unwrap();
        assert_eq!(buf[..4], 8u32.to_ne_bytes());
        let mut r = &buf[..];
        assert_eq!(read_frame(&mut r).unwrap().unwrap(), b"{\"id\":1}");
        assert_eq!(
            read_frame(&mut r).unwrap(),
            None,
            "a clean EOF ends the stream"
        );

        let huge = ((MAX_FRAME + 1) as u32).to_ne_bytes();
        assert!(read_frame(&mut &huge[..]).is_err());
        assert!(write_frame(&mut Vec::new(), &vec![b' '; MAX_FRAME + 1]).is_err());
    }

    #[test]
    fn serves_requests_privately_and_refuses_a_second_server() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("run").join("passgui.sock");
        let listener = listen(&path).unwrap();
        let dir_mode = fs::metadata(path.parent().unwrap()).unwrap().mode() & 0o777;
        assert_eq!(dir_mode, 0o700);
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);

        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_by_server = seen.clone();
        serve(listener, move |env: Envelope, out: Outbox| {
            seen_by_server.lock().unwrap().push(env.id);
            super::super::protocol::Reply::new(env.id, out).ok(json!({ "pong": true }));
        });

        let reply = request(
            &path,
            &json!({ "id": 42, "type": "status" }),
            Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(reply, json!({ "id": 42, "ok": true, "pong": true }));
        let bad = request(
            &path,
            &json!({ "id": 43, "type": "nope" }),
            Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(bad["error"], "bad_request");
        assert_eq!(bad["id"], 43);
        assert_eq!(*seen.lock().unwrap(), vec![42]);

        let second = listen(&path).unwrap_err();
        assert_eq!(second.kind(), io::ErrorKind::AddrInUse);
    }

    #[test]
    fn a_socket_others_can_reach_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let path = run.join("passgui.sock");
        let listener = listen(&path).unwrap();
        serve(listener, |env: Envelope, out: Outbox| {
            super::super::protocol::Reply::new(env.id, out).ok(json!({}));
        });
        let ping = json!({ "id": 1, "type": "status" });
        assert!(request(&path, &ping, Duration::from_secs(5)).is_some());

        // A directory others can enter: someone else may have made it, or put the socket there.
        fs::set_permissions(&run, fs::Permissions::from_mode(0o755)).unwrap();
        let err = connect(&path).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        assert!(request(&path, &ping, Duration::from_secs(5)).is_none());

        // Not a socket.
        fs::set_permissions(&run, fs::Permissions::from_mode(0o700)).unwrap();
        let file = run.join("not-a-socket");
        fs::write(&file, b"").unwrap();
        assert_eq!(
            connect(&file).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
    }

    #[test]
    fn a_stale_socket_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("passgui.sock");
        drop(UnixListener::bind(&path).unwrap());
        assert!(path.exists());
        listen(&path).unwrap();
    }
}
