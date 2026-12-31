//! Fake GitHub Releases HTTP server on `127.0.0.1` for update fetcher component tests.
//!
//! Mirrors GitHub's redirect flow:
//!   `/releases/latest/download/update.json`
//!     -> 302 `/releases/download/<tag>/update.json`
//!     -> 302 `/assets/<tag>/update.json`
//!     -> 200 (bytes)

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct RecordedRequest {
    pub method: String,
    pub path: String,
    pub headers: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
pub enum RouteAction {
    /// Normal 200 OK with exact body bytes.
    Ok(Vec<u8>),
    /// 302 Found redirecting to `Location`.
    Redirect(String),
    /// Advertise `declared_len` bytes, send `chunk` (shorter), then close the socket abruptly.
    CutOff { declared_len: usize, chunk: Vec<u8> },
    /// Send body in small chunks with a pause between chunks (for cancellation tests).
    Trickle {
        body: Vec<u8>,
        chunk_size: usize,
        delay: Duration,
    },
    /// Accept the connection and never answer until `duration` elapses (for timeout tests).
    Hang(Duration),
    /// HTTP status code with empty body.
    Status(u16),
}

#[derive(Default)]
pub struct ServerState {
    pub routes: BTreeMap<String, RouteAction>,
    pub requests: Vec<RecordedRequest>,
}

pub struct FakeReleases {
    pub base_url: String,
    pub state: Arc<Mutex<ServerState>>,
}

impl FakeReleases {
    pub fn start() -> Self {
        Self::start_on("127.0.0.1:0")
    }

    pub fn start_on(addr_spec: &str) -> Self {
        let listener = TcpListener::bind(addr_spec).expect("bind loopback");
        let addr = listener.local_addr().unwrap();
        let base_url = format!("http://{addr}/");
        let state = Arc::new(Mutex::new(ServerState::default()));
        let shared = state.clone();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let shared = shared.clone();
                thread::spawn(move || handle_connection(stream, &shared));
            }
        });
        Self { base_url, state }
    }

    pub fn clear_routes(&self) {
        self.state.lock().unwrap().routes.clear();
    }

    pub fn set_route(&self, path: impl Into<String>, action: RouteAction) {
        self.state
            .lock()
            .unwrap()
            .routes
            .insert(path.into(), action);
    }

    /// Installs a standard GitHub-like release layout for `tag`.
    pub fn serve_release(
        &self,
        tag: &str,
        manifest: Vec<u8>,
        sig: Vec<u8>,
        artifact_name: &str,
        artifact_bytes: Vec<u8>,
    ) {
        let mut s = self.state.lock().unwrap();
        s.routes.insert(
            "/releases/latest/download/update.json".into(),
            RouteAction::Redirect(format!("/releases/download/{tag}/update.json")),
        );
        s.routes.insert(
            format!("/releases/download/{tag}/update.json"),
            RouteAction::Redirect(format!("/assets/{tag}/update.json")),
        );
        s.routes.insert(
            format!("/assets/{tag}/update.json"),
            RouteAction::Ok(manifest),
        );
        s.routes.insert(
            format!("/releases/download/{tag}/update.json.sig"),
            RouteAction::Redirect(format!("/assets/{tag}/update.json.sig")),
        );
        s.routes.insert(
            format!("/assets/{tag}/update.json.sig"),
            RouteAction::Ok(sig),
        );
        s.routes.insert(
            format!("/releases/download/{tag}/{artifact_name}"),
            RouteAction::Redirect(format!("/assets/{tag}/{artifact_name}")),
        );
        s.routes.insert(
            format!("/assets/{tag}/{artifact_name}"),
            RouteAction::Ok(artifact_bytes),
        );
    }

    pub fn requests(&self) -> Vec<RecordedRequest> {
        self.state.lock().unwrap().requests.clone()
    }
}

fn handle_connection(mut stream: TcpStream, state: &Mutex<ServerState>) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut req_line = String::new();
    if reader.read_line(&mut req_line).unwrap_or(0) == 0 {
        return;
    }
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_owned();
    let path = parts.next().unwrap_or("").to_owned();

    let mut headers = BTreeMap::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
        }
    }

    let action = {
        let mut guard = state.lock().unwrap();
        guard.requests.push(RecordedRequest {
            method,
            path: path.clone(),
            headers,
        });
        guard.routes.get(&path).cloned()
    };

    match action {
        Some(RouteAction::Ok(body)) => {
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
            let _ = stream.flush();
        }
        Some(RouteAction::Redirect(loc)) => {
            let head = format!(
                "HTTP/1.1 302 Found\r\nLocation: {loc}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.flush();
        }
        Some(RouteAction::CutOff {
            declared_len,
            chunk,
        }) => {
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {declared_len}\r\nConnection: close\r\n\r\n"
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&chunk);
            let _ = stream.flush();
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
        Some(RouteAction::Trickle {
            body,
            chunk_size,
            delay,
        }) => {
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.flush();
            for chunk in body.chunks(chunk_size.max(1)) {
                if stream.write_all(chunk).is_err() {
                    break;
                }
                let _ = stream.flush();
                thread::sleep(delay);
            }
        }
        Some(RouteAction::Hang(duration)) => {
            thread::sleep(duration);
        }
        Some(RouteAction::Status(code)) => {
            let head =
                format!("HTTP/1.1 {code} Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.flush();
        }
        None => {
            let head = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.flush();
        }
    }
}
