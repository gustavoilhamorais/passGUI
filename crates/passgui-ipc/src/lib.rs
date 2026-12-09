#![forbid(unsafe_code)]
//! Shared Native Messaging framing and private Unix socket primitives used by `passgui`,
//! `passgui-native-host`, and `passgui-native-relay`.

use serde_json::{Value, json};
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

/// Browsers refuse messages from a host larger than 1 MiB.
pub const MAX_FRAME: usize = 1024 * 1024;

/// The user's uid, read from `home` (std has no safe `getuid`). Fails closed if `home` cannot be
/// inspected rather than falling back to `0`.
pub fn own_uid_for(home: &Path) -> io::Result<u32> {
    Ok(fs::metadata(home)?.uid())
}

/// The user's uid, read from `$HOME`. Fails closed if `$HOME` is unset or unreadable.
pub fn own_uid() -> io::Result<u32> {
    let home = std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .ok_or_else(|| io::Error::new(io::ErrorKind::PermissionDenied, "$HOME isn't set"))?;
    own_uid_for(Path::new(&home))
}

/// `PASSGUI_SOCKET`, else `$XDG_RUNTIME_DIR/passgui/passgui.sock` on Linux and
/// `$TMPDIR/passgui/passgui.sock` on macOS (both private to the user). Without a runtime
/// directory, `/tmp/passgui-<uid>/` stands in.
pub fn socket_path() -> PathBuf {
    if let Some(p) = std::env::var_os("PASSGUI_SOCKET").filter(|p| !p.is_empty()) {
        return PathBuf::from(p);
    }
    let dir = if cfg!(target_os = "macos") {
        std::env::temp_dir().join("passgui")
    } else if let Some(run) = std::env::var_os("XDG_RUNTIME_DIR").filter(|p| !p.is_empty()) {
        PathBuf::from(run).join("passgui")
    } else {
        std::env::temp_dir().join(format!("passgui-{}", own_uid().unwrap_or(0)))
    };
    dir.join("passgui.sock")
}

/// Verifies `path` is a Unix socket owned by this user inside a directory owned by this user with
/// mode `0700` (no group/other bits).
pub fn check_private(path: &Path) -> io::Result<()> {
    let refuse = |what: &str| {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{} {what}", path.display()),
        ))
    };
    let uid = own_uid()?;
    let dir = path.parent().unwrap_or(Path::new("."));
    let d = fs::symlink_metadata(dir)?;
    if !d.is_dir() || d.uid() != uid || d.mode() & 0o077 != 0 {
        return refuse("isn't in a directory only you can enter");
    }
    let s = fs::symlink_metadata(path)?;
    if !s.file_type().is_socket() || s.uid() != uid {
        return refuse("isn't a socket of yours");
    }
    Ok(())
}

/// Connects to the passGUI listening at `path`, once [`check_private`] passes.
pub fn connect(path: &Path) -> io::Result<UnixStream> {
    check_private(path)?;
    UnixStream::connect(path)
}

pub fn read_frame(r: &mut impl Read) -> io::Result<Option<Vec<u8>>> {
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

pub fn write_frame(w: &mut impl Write, body: &[u8]) -> io::Result<()> {
    let len = u32::try_from(body.len())
        .ok()
        .filter(|&l| l as usize <= MAX_FRAME)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "message too large"))?;
    w.write_all(&len.to_ne_bytes())?;
    w.write_all(body)?;
    w.flush()
}

/// Relays Native Messaging frames between stdin/stdout and `stream` until either side closes.
pub fn relay(stream: UnixStream) -> io::Result<()> {
    let mut to_passgui = stream.try_clone()?;
    // Browser → passGUI: whole frames, so a message never interleaves with another.
    std::thread::spawn(move || {
        let mut stdin = io::stdin().lock();
        while let Ok(Some(frame)) = read_frame(&mut stdin) {
            if write_frame(&mut to_passgui, &frame).is_err() {
                break;
            }
        }
        // The browser closed the port: passGUI sees the connection end.
        let _ = to_passgui.shutdown(std::net::Shutdown::Both);
    });
    // passGUI → browser.
    let mut from_passgui = stream;
    let mut stdout = io::stdout().lock();
    while let Some(frame) = read_frame(&mut from_passgui)? {
        write_frame(&mut stdout, &frame)?;
    }
    Ok(())
}

/// Answers every incoming Native Messaging request with an `unavailable` error containing `message`.
pub fn refuse_all(message: &str) -> io::Result<()> {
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

    #[test]
    fn frames_round_trip_and_oversized_ones_are_refused() {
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
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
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
    }
}
