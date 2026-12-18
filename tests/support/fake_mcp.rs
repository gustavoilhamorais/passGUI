//! A fake Orkestia MCP server on 127.0.0.1 for the Orkestia Vault tests: it speaks the same
//! JSON-RPC-over-SSE the real server does (`tests/fixtures/orkestia/*.sse` are real answers with
//! every identifier replaced) and keeps an in-memory vault, so writes and deletes show up in the
//! next listing. It records each request (method, tool, workflow and its non-value inputs) so
//! tests can check what passGUI sent; values are recorded only as their length.

#![allow(dead_code)]

use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;

pub const KEY: &str = "ork_test_key_0123456789";
pub const ORG: &str = "0f1e2d3c4b5a69788796a5b4c3d2e1f0";

#[derive(Clone, Debug, PartialEq)]
pub struct Logged {
    pub method: String,
    pub tool: String,
    pub workflow: String,
    pub data: Value,
    pub authorized: bool,
}

#[derive(Clone, Debug)]
pub struct Secret {
    pub value: String,
    pub description: String,
    pub labels: Map<String, Value>,
    pub versions: Vec<(u64, &'static str)>,
}

#[derive(Default)]
pub struct Vault {
    pub secrets: BTreeMap<String, Secret>,
    pub log: Vec<Logged>,
    /// `vault.secret.read` answers with the value (else it's refused, like the real server).
    pub releases_values: bool,
    /// Answer as a plain JSON body instead of an event stream.
    pub plain_json: bool,
}

pub struct FakeMcp {
    pub url: String,
    pub vault: Arc<Mutex<Vault>>,
}

impl FakeMcp {
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind 127.0.0.1");
        let url = format!("http://{}/mcp", listener.local_addr().unwrap());
        let vault = Arc::new(Mutex::new(Vault::default()));
        let shared = vault.clone();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let shared = shared.clone();
                thread::spawn(move || serve(stream, &shared));
            }
        });
        Self { url, vault }
    }

    pub fn with_secret(self, path: &str, value: &str, description: &str, labels: Value) -> Self {
        self.vault.lock().unwrap().secrets.insert(
            path.to_owned(),
            Secret {
                value: value.to_owned(),
                description: description.to_owned(),
                labels: labels.as_object().cloned().unwrap_or_default(),
                versions: vec![(1, "active")],
            },
        );
        self
    }

    pub fn log(&self) -> Vec<Logged> {
        self.vault.lock().unwrap().log.clone()
    }

    pub fn workflows(&self) -> Vec<String> {
        self.log()
            .into_iter()
            .filter(|l| !l.workflow.is_empty())
            .map(|l| l.workflow)
            .collect()
    }

    pub fn secret(&self, path: &str) -> Option<Secret> {
        self.vault.lock().unwrap().secrets.get(path).cloned()
    }
}

fn serve(stream: TcpStream, vault: &Mutex<Vault>) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    loop {
        let mut request_line = String::new();
        if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
            return;
        }
        let mut length = 0usize;
        let mut authorized = false;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            let (name, value) = line.split_once(':').unwrap_or((line, ""));
            let value = value.trim();
            match name.to_ascii_lowercase().as_str() {
                "content-length" => length = value.parse().unwrap_or(0),
                "authorization" => authorized = value == format!("Bearer {KEY}"),
                _ => {}
            }
        }
        let mut body = vec![0u8; length];
        reader.read_exact(&mut body).unwrap();
        let mut out = stream.try_clone().unwrap();
        if !authorized {
            let body =
                r#"{"error": "invalid_token", "error_description": "Authentication failed."}"#;
            respond(&mut out, "401 Unauthorized", "application/json", body);
            vault.lock().unwrap().log.push(Logged {
                method: "unauthorized".into(),
                tool: String::new(),
                workflow: String::new(),
                data: Value::Null,
                authorized: false,
            });
            continue;
        }
        let req: Value = serde_json::from_slice(&body).unwrap();
        let method = req["method"].as_str().unwrap_or("").to_owned();
        let Some(id) = req.get("id").cloned() else {
            // A notification.
            respond(&mut out, "202 Accepted", "application/json", "");
            continue;
        };
        let mut v = vault.lock().unwrap();
        let (tool, workflow, data) = (
            req["params"]["name"].as_str().unwrap_or("").to_owned(),
            req["params"]["arguments"]["workflow_type"]
                .as_str()
                .unwrap_or("")
                .to_owned(),
            redacted(&req["params"]["arguments"]["initial_data"]),
        );
        v.log.push(Logged {
            method: method.clone(),
            tool: tool.clone(),
            workflow: workflow.clone(),
            data,
            authorized,
        });
        let result = match method.as_str() {
            "initialize" => json!({
                "protocolVersion": "2025-03-26",
                "serverInfo": { "name": "fake-orkestia", "version": "1.0" },
                "capabilities": { "tools": {} },
            }),
            "tools/call" => tool_result(&mut v, &tool, &req["params"]["arguments"]),
            _ => json!({}),
        };
        let message = json!({ "jsonrpc": "2.0", "id": id, "result": result });
        if v.plain_json {
            respond(&mut out, "200 OK", "application/json", &message.to_string());
        } else {
            let sse = format!(
                "event: message\r\ndata: {{\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\"}}\r\n\r\n\
                 event: message\r\ndata: {message}\r\n\r\n"
            );
            respond(&mut out, "200 OK", "text/event-stream", &sse);
        }
    }
}

fn respond(out: &mut TcpStream, status: &str, content_type: &str, body: &str) {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    let _ = out.write_all(head.as_bytes());
    let _ = out.write_all(body.as_bytes());
    let _ = out.flush();
}

/// `initial_data` with any `value` replaced by its length.
fn redacted(data: &Value) -> Value {
    let mut d = data.clone();
    if let Some(v) = d.get_mut("value") {
        let n = v.as_str().map_or(0, str::len);
        *v = json!(format!("<{n} bytes>"));
    }
    d
}

/// A fixture's tool output (the JSON inside `content[0].text`).
pub fn fixture(name: &str) -> Value {
    let path = format!(
        "{}/tests/fixtures/orkestia/{name}.sse",
        env!("CARGO_MANIFEST_DIR")
    );
    let raw = std::fs::read_to_string(path).unwrap();
    let line = raw.lines().find(|l| l.starts_with("data: ")).unwrap();
    let msg: Value = serde_json::from_str(&line[6..]).unwrap();
    serde_json::from_str(msg["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
}

/// `tools/call` result: the output both as text and as structured content.
fn wrap(out: Value) -> Value {
    json!({
        "content": [{ "type": "text", "text": out.to_string() }],
        "isError": false,
        "structuredContent": out,
    })
}

/// A finished run, shaped like the real server's (from the list fixture).
fn run(kind: &str, ok: bool, state: Value) -> Value {
    let mut r = fixture("list");
    r["workflow_type"] = json!(kind);
    r["state_data"] = state;
    if !ok {
        r["state_name"] = json!("failed");
        r["terminal_status"] = json!("failed");
    }
    r
}

fn failed(kind: &str, reason: &str, kind_name: &str) -> Value {
    run(
        kind,
        false,
        json!({ "failure_reason": reason, "failure_type": kind_name, "failed_at_state": "pending" }),
    )
}

fn tool_result(v: &mut Vault, tool: &str, args: &Value) -> Value {
    if tool == "whoami" {
        return wrap(fixture("whoami"));
    }
    if tool != "start_workflow" {
        return wrap(
            json!({ "code": "UNKNOWN_TOOL", "error": "NotFound", "message": "no such tool" }),
        );
    }
    let kind = args["workflow_type"].as_str().unwrap_or("");
    let data = &args["initial_data"];
    if let Some(org) = data["organization_uuid"].as_str()
        && org.replace('-', "").to_ascii_lowercase() != ORG
    {
        return wrap(failed(kind, "Organization mismatch", "ValidationError"));
    }
    if data["mount"].as_str().is_some_and(|m| m != "kv") {
        return wrap(failed(
            kind,
            "Validation failed: mount: mount must be one of kv",
            "ValidationError",
        ));
    }
    let path = data["path"].as_str().unwrap_or("").to_owned();
    let out = match kind {
        "vault.secret.list" => {
            let prefix = data["prefix"].as_str().unwrap_or("");
            let items: Vec<Value> = v
                .secrets
                .iter()
                .filter(|(p, _)| p.starts_with(prefix))
                .map(|(p, s)| {
                    json!({
                        "entry_uuid": "00000000-0000-0000-0000-00000000f0f3",
                        "path": p,
                        "current_version": s.versions.last().map_or(0, |x| x.0),
                        "description": s.description,
                        "updated_at": "2026-12-18T14:47:53.185437+00:00",
                    })
                })
                .collect();
            run(
                kind,
                true,
                json!({ "mount": "kv", "count": items.len(), "items": items }),
            )
        }
        "vault.secret.metadata.get" => match v.secrets.get(&path) {
            None => fixture("metadata-not-found"),
            Some(s) => {
                let mut m = fixture("metadata");
                let sd = &mut m["state_data"];
                sd["path"] = json!(path);
                sd["description"] = json!(s.description);
                sd["custom_metadata"] = Value::Object(s.labels.clone());
                sd["current_version"] = json!(s.versions.last().map_or(0, |x| x.0));
                sd["versions"] = json!(
                    s.versions
                        .iter()
                        .map(|(n, st)| json!({
                            "version": n,
                            "state": st,
                            "created_at": "2026-12-18T14:47:53.185437+00:00",
                            "created_by": "member:0000000000000000000000000000f0f2",
                        }))
                        .collect::<Vec<_>>()
                );
                m
            }
        },
        "vault.secret.read" => {
            if !v.releases_values {
                fixture("read-refused")
            } else {
                match v.secrets.get(&path) {
                    None => fixture("metadata-not-found"),
                    Some(s) => run(
                        kind,
                        true,
                        json!({
                            "path": path,
                            "version": s.versions.last().map_or(0, |x| x.0),
                            "current_version": s.versions.last().map_or(0, |x| x.0),
                            "token": s.value,
                        }),
                    ),
                }
            }
        }
        "vault.secret.write" => {
            let cas = data["cas"].as_u64();
            let current = v
                .secrets
                .get(&path)
                .and_then(|s| s.versions.last().map(|x| x.0));
            let conflict = match (cas, current) {
                (Some(0), Some(_)) => true,
                (Some(n), Some(c)) => n != c,
                (Some(n), None) => n != 0,
                (None, _) => false,
            };
            if conflict {
                let mut c = fixture("write-conflict");
                c["state_data"]["path"] = json!(path);
                c
            } else {
                let next = current.unwrap_or(0) + 1;
                let entry = v.secrets.entry(path.clone()).or_insert(Secret {
                    value: String::new(),
                    description: String::new(),
                    labels: Map::new(),
                    versions: Vec::new(),
                });
                entry.value = data["value"].as_str().unwrap_or("").to_owned();
                if let Some(d) = data["description"].as_str() {
                    entry.description = d.to_owned();
                }
                if let Some(l) = data["custom_metadata"].as_object() {
                    entry.labels = l.clone();
                }
                entry.versions.push((next, "active"));
                let mut w = fixture("write-created");
                w["state_data"]["path"] = json!(path);
                w["state_data"]["version"] = json!(next);
                w["state_data"]["created"] = json!(current.is_none());
                w
            }
        }
        "vault.secret.metadata.delete" => match v.secrets.remove(&path) {
            None => fixture("metadata-not-found"),
            Some(s) => {
                let mut d = fixture("metadata-delete");
                d["state_data"]["path"] = json!(path);
                d["state_data"]["versions_removed"] = json!(s.versions.len());
                d
            }
        },
        _ => json!({ "code": "WORKFLOW_NOT_FOUND", "error": "NotFound", "message": "unknown" }),
    };
    wrap(out)
}
