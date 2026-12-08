#![forbid(unsafe_code)]
//! `passgui-native-host`: the program browsers start for passGUI's extension (Native
//! Messaging). It relays the extension's messages to the running passGUI over its Unix socket
//! and passGUI's answers back, frame by frame, and starts passGUI in the background if it isn't
//! running. It holds no secrets and decides nothing: passGUI checks every request.
//!
//! Browsers pass the extension's origin (Chromium) or the manifest path and extension ID
//! (Firefox) as arguments. They're ignored: the host manifest already limits which extension
//! may start this program.

use passgui::browser::hosts::LAUNCHER_FILE;
use passgui::browser::ipc::{self, read_frame, write_frame};
use serde_json::{Value, json};
use std::io::{self, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Browsers refuse messages from a host larger than this.
const MAX_TO_BROWSER: usize = 1024 * 1024;
const LAUNCH_WAIT: Duration = Duration::from_secs(15);

fn main() {
    let socket = ipc::socket_path();
    let stream = UnixStream::connect(&socket)
        .ok()
        .or_else(|| launch_and_connect(&socket));
    let result = match stream {
        Some(stream) => relay(stream),
        None => refuse_all(),
    };
    if let Err(e) = result {
        eprintln!("passgui-native-host: {e}");
        std::process::exit(1);
    }
}

/// Starts passGUI hidden in the tray and waits for its socket.
fn launch_and_connect(socket: &Path) -> Option<UnixStream> {
    let program = launcher()?;
    Command::new(&program)
        .arg("--background")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        // Its own process group: when the browser ends this host, passGUI keeps running.
        .process_group(0)
        .spawn()
        .ok()?;
    let start = Instant::now();
    while start.elapsed() < LAUNCH_WAIT {
        if let Ok(s) = UnixStream::connect(socket) {
            return Some(s);
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    None
}

/// What starts passGUI: the program recorded at install time (an AppImage), else the `passgui`
/// beside this host.
fn launcher() -> Option<PathBuf> {
    let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    if let Ok(recorded) = std::fs::read_to_string(dir.join(LAUNCHER_FILE)) {
        let p = PathBuf::from(recorded.trim());
        if p.is_file() {
            return Some(p);
        }
    }
    Some(dir.join("passgui")).filter(|p| p.is_file())
}

fn relay(stream: UnixStream) -> io::Result<()> {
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
        if frame.len() > MAX_TO_BROWSER {
            continue;
        }
        write_frame(&mut stdout, &frame)?;
    }
    Ok(())
}

/// passGUI couldn't be reached: every request gets an `unavailable` answer, so the extension
/// can say so (and fall back to the browser's own passkeys).
fn refuse_all() -> io::Result<()> {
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
            "message": "passGUI isn't running and couldn't be started.",
        });
        write_frame(&mut stdout, &serde_json::to_vec(&body)?)?;
        stdout.flush()?;
    }
    Ok(())
}
