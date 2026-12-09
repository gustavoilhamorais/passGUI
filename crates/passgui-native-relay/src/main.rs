#![forbid(unsafe_code)]
//! `passgui-native-relay`: minimal Native Messaging relay for sandboxed Flatpak browsers.
//!
//! Relays Native Messaging frames between the browser's stdin/stdout and passGUI's Unix socket.
//! Holds no secrets, decides nothing, and contains no process-spawning code: if passGUI isn't
//! reachable, it fails closed with an `unavailable` answer.

use serde_json::{Value, json};
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

/// Browsers refuse messages from a host larger than 1 MiB.
const MAX_FRAME: usize = 1024 * 1024;

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--check") {
        return;
    }

    let socket = socket_path();
    let result = match connect(&socket) {
        Ok(stream) => relay(stream),
        Err(_) => {
            let in_flatpak = Path::new("/.flatpak-info").is_file();
            refuse_all(unavailable_message(&socket, in_flatpak))
        }
    };
    if let Err(e) = result {
        eprintln!("passgui-native-relay: {e}");
        std::process::exit(1);
    }
}

/// `PASSGUI_SOCKET`, else `$XDG_RUNTIME_DIR/passgui/passgui.sock` on Linux and
/// `$TMPDIR/passgui/passgui.sock` on macOS. Without a runtime directory, `/tmp/passgui-<uid>/`
/// stands in.
fn socket_path() -> PathBuf {
    if let Some(p) = std::env::var_os("PASSGUI_SOCKET").filter(|p| !p.is_empty()) {
        return PathBuf::from(p);
    }
    let dir = if cfg!(target_os = "macos") {
        std::env::temp_dir().join("passgui")
    } else if let Some(run) = std::env::var_os("XDG_RUNTIME_DIR").filter(|p| !p.is_empty()) {
        PathBuf::from(run).join("passgui")
    } else {
        std::env::temp_dir().join(format!("passgui-{}", own_uid()))
    };
    dir.join("passgui.sock")
}

/// The user's uid, read from their home directory (std has no safe `getuid`).
fn own_uid() -> u32 {
    std::env::var_os("HOME")
        .and_then(|h| fs::metadata(h).ok())
        .map_or(0, |m| m.uid())
}

/// Connects to passGUI's socket only after verifying it sits in a 0700 directory owned by this user
/// and is itself a socket owned by this user.
fn connect(path: &Path) -> io::Result<UnixStream> {
    check_private(path)?;
    UnixStream::connect(path)
}

fn check_private(path: &Path) -> io::Result<()> {
    let refuse = |what: &str| {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{} {what}", path.display()),
        ))
    };
    let uid = own_uid();
    let dir = path.parent().unwrap_or(Path::new("."));
    let d = fs::symlink_metadata(dir)?;
    if !d.is_dir() || (uid != 0 && d.uid() != uid) || d.mode() & 0o077 != 0 {
        return refuse("isn't in a directory only you can enter");
    }
    let s = fs::symlink_metadata(path)?;
    if !s.file_type().is_socket() || (uid != 0 && s.uid() != uid) {
        return refuse("isn't a socket of yours");
    }
    Ok(())
}

fn read_frame(r: &mut impl Read) -> io::Result<Option<Vec<u8>>> {
    let mut len = [0u8; 4];
    match r.read_exact(&mut len) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_ne_bytes(len) as usize;
    if len > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "message too large",
        ));
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body)?;
    Ok(Some(body))
}

fn write_frame(w: &mut impl Write, body: &[u8]) -> io::Result<()> {
    let len = u32::try_from(body.len())
        .ok()
        .filter(|&l| l as usize <= MAX_FRAME)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "message too large"))?;
    w.write_all(&len.to_ne_bytes())?;
    w.write_all(body)?;
    w.flush()
}

fn relay(stream: UnixStream) -> io::Result<()> {
    let mut to_passgui = stream.try_clone()?;
    std::thread::spawn(move || {
        let mut stdin = io::stdin().lock();
        while let Ok(Some(frame)) = read_frame(&mut stdin) {
            if write_frame(&mut to_passgui, &frame).is_err() {
                break;
            }
        }
        let _ = to_passgui.shutdown(std::net::Shutdown::Both);
    });
    let mut from_passgui = stream;
    let mut stdout = io::stdout().lock();
    while let Some(frame) = read_frame(&mut from_passgui)? {
        if frame.len() > MAX_FRAME {
            continue;
        }
        write_frame(&mut stdout, &frame)?;
    }
    Ok(())
}

/// Diagnostic text when passGUI cannot be reached. `in_flatpak` only chooses the wording; no
/// process is ever spawned.
fn unavailable_message(socket: &Path, in_flatpak: bool) -> &'static str {
    if in_flatpak && !socket.parent().is_some_and(Path::is_dir) {
        "passGUI isn't reachable from this Flatpak browser. Start passGUI, then restart the browser."
    } else {
        "passGUI isn't running. Open passGUI and try again."
    }
}

fn refuse_all(message: &str) -> io::Result<()> {
    let mut stdin = io::stdin().lock();
    let mut stdout = io::stdout().lock();
    while let Some(frame) = read_frame(&mut stdin)? {
        let id = serde_json::from_slice::<Value>(&frame)
            .ok()
            .and_then(|v| v.get("id").cloned())
            .unwrap_or(Value::Null);
        let body = json!({
            "id": id,
            "ok": false,
            "error": "unavailable",
            "message": message,
        });
        write_frame(&mut stdout, &serde_json::to_vec(&body)?)?;
        stdout.flush()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixListener;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_tempdir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "passgui-relay-test-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn frames_round_trip_and_reject_oversized() {
        let mut buf = Vec::new();
        write_frame(&mut buf, br#"{"id":1}"#).unwrap();
        assert_eq!(buf[..4], 8u32.to_ne_bytes());
        let mut r = &buf[..];
        assert_eq!(read_frame(&mut r).unwrap().unwrap(), br#"{"id":1}"#);
        assert_eq!(read_frame(&mut r).unwrap(), None);

        let huge = ((MAX_FRAME + 1) as u32).to_ne_bytes();
        assert!(read_frame(&mut &huge[..]).is_err());
        assert!(write_frame(&mut Vec::new(), &vec![b' '; MAX_FRAME + 1]).is_err());
    }

    #[test]
    fn check_private_enforces_mode_and_socket_type() {
        let root = unique_tempdir("private");
        let run = root.join("run");
        fs::create_dir(&run).unwrap();
        fs::set_permissions(&run, fs::Permissions::from_mode(0o700)).unwrap();
        let sock = run.join("passgui.sock");
        let _listener = UnixListener::bind(&sock).unwrap();

        assert!(check_private(&sock).is_ok());

        fs::set_permissions(&run, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            check_private(&sock).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );

        fs::set_permissions(&run, fs::Permissions::from_mode(0o700)).unwrap();
        let file = run.join("not-a-socket");
        fs::write(&file, b"").unwrap();
        assert_eq!(
            check_private(&file).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn unavailable_message_distinguishes_missing_flatpak_mount() {
        let missing = Path::new("/nonexistent/passgui/passgui.sock");
        assert!(unavailable_message(missing, true).contains("restart the browser"));
        assert!(!unavailable_message(missing, false).contains("restart the browser"));

        let existing = std::env::temp_dir().join("passgui.sock");
        assert!(!unavailable_message(&existing, true).contains("restart the browser"));
    }
}
