#![forbid(unsafe_code)]
//! `passgui-native-relay`: minimal Native Messaging relay for sandboxed Flatpak browsers.
//!
//! Relays Native Messaging frames between the browser's stdin/stdout and passGUI's Unix socket.
//! Holds no secrets, decides nothing, and contains no process-spawning code: if passGUI isn't
//! reachable, it fails closed with an `unavailable` answer.

use std::io;
use std::path::Path;

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--check") {
        return;
    }

    let socket = passgui_ipc::socket_path();
    let result = match passgui_ipc::connect(&socket) {
        Ok(stream) => passgui_ipc::relay(stream),
        Err(e) => {
            eprintln!("passgui-native-relay: {e}");
            let in_flatpak = Path::new("/.flatpak-info").is_file();
            passgui_ipc::refuse_all(unavailable_message(&socket, in_flatpak, e.kind()))
        }
    };
    if let Err(e) = result {
        eprintln!("passgui-native-relay: {e}");
        std::process::exit(1);
    }
}

/// Diagnostic text when passGUI cannot be reached. `in_flatpak` only chooses the wording; no
/// process is ever spawned.
fn unavailable_message(socket: &Path, in_flatpak: bool, kind: io::ErrorKind) -> &'static str {
    if kind == io::ErrorKind::PermissionDenied {
        "passGUI's socket isn't private; refusing to connect."
    } else if in_flatpak && !socket.parent().is_some_and(Path::is_dir) {
        "passGUI isn't reachable from this Flatpak browser. Start passGUI, then restart the browser."
    } else {
        "passGUI isn't running. Open passGUI and try again."
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_message_distinguishes_permission_denied_and_missing_flatpak_mount() {
        let missing = Path::new("/nonexistent/passgui/passgui.sock");
        assert!(
            unavailable_message(missing, true, io::ErrorKind::PermissionDenied)
                .contains("isn't private")
        );
        assert!(
            unavailable_message(missing, true, io::ErrorKind::NotFound)
                .contains("restart the browser")
        );
        assert!(
            !unavailable_message(missing, false, io::ErrorKind::NotFound)
                .contains("restart the browser")
        );

        let existing = std::env::temp_dir().join("passgui.sock");
        assert!(
            !unavailable_message(&existing, true, io::ErrorKind::NotFound)
                .contains("restart the browser")
        );
    }
}
