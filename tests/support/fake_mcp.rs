//! A fake Orkestia MCP server on 127.0.0.1 for the Orkestia Vault tests and the demo
//! (`examples/fake_orkestia.rs`): it speaks the same JSON-RPC-over-SSE the real server does
//! (`tests/fixtures/orkestia/*.sse` are real answers with every identifier replaced) and keeps an
//! in-memory vault with values, access rules, usage bindings and an audit log, so changes show up
//! in the next answer. It records each request (method, tool, workflow and its non-value inputs)
//! so tests can check what passGUI sent; values are recorded only as their length.

#![allow(dead_code)]

use passgui::orkestia::client::date_of;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const KEY: &str = "ork_test_key_0123456789";
pub const ORG: &str = "0f1e2d3c4b5a69788796a5b4c3d2e1f0";
/// The member the key signs in as.
pub const ME: &str = "3e8a61f2c4d07b954e1a2b3c4d5e6f70";

#[derive(Clone, Debug, PartialEq)]
pub struct Logged {
    pub method: String,
    pub tool: String,
    pub workflow: String,
    pub data: Value,
    pub authorized: bool,
}

#[derive(Clone, Debug)]
pub struct Version {
    pub number: u64,
    pub state: &'static str,
    pub by: String,
    pub at: String,
}

#[derive(Clone, Debug, Default)]
pub struct Secret {
    pub value: String,
    pub description: String,
    pub labels: Map<String, Value>,
    pub versions: Vec<Version>,
    pub rules: Vec<Value>,
    pub usage: Option<Value>,
}

impl Secret {
    pub fn current(&self) -> u64 {
        self.versions.last().map_or(0, |v| v.number)
    }
}

#[derive(Default)]
pub struct Vault {
    pub secrets: BTreeMap<String, Secret>,
    pub log: Vec<Logged>,
    /// Audit events, oldest first.
    pub audit: Vec<Value>,
    /// The key may not read the audit log.
    pub audit_denied: bool,
    /// The organization's saved workflows, as `data.composition.list` answers them.
    pub compositions: Vec<Value>,
    /// The key may not list them.
    pub compositions_denied: bool,
    /// Answer as a plain JSON body instead of an event stream.
    pub plain_json: bool,
    /// whoami's organization name and e-mail, when not the fixture's.
    pub signed_in: Option<(String, String)>,
    /// How long each answer takes.
    pub delay: Duration,
}

impl Vault {
    /// A new secret at version 1, written by the key's member.
    pub fn insert(&mut self, path: &str, value: &str, description: &str, labels: Value, at: &str) {
        self.secrets.insert(
            path.to_owned(),
            Secret {
                value: value.to_owned(),
                description: description.to_owned(),
                labels: labels.as_object().cloned().unwrap_or_default(),
                versions: vec![Version {
                    number: 1,
                    state: "active",
                    by: format!("member:{ME}"),
                    at: at.to_owned(),
                }],
                ..Default::default()
            },
        );
    }

    /// Records an audit event, as the real vault does.
    #[allow(clippy::too_many_arguments)]
    pub fn record(
        &mut self,
        path: &str,
        operation: &str,
        outcome: &str,
        (kind, reference): (&str, &str),
        reason: &str,
        workflow_type: &str,
        version: Option<u64>,
    ) {
        let mut event = json!({
            "at": now(),
            "mount": "kv",
            "operation": operation,
            "outcome": outcome,
            "path": path,
            "principal_kind": kind,
            "principal_ref": reference,
            "reason": reason,
            "run_id": "wf_fixture",
            "seq": self.audit.len() + 1,
            "workflow_type": workflow_type,
        });
        if let Some(v) = version {
            event["version"] = json!(v);
        }
        self.audit.push(event);
    }

    /// A new version written by someone else, `by` like `agent:0b9f…`.
    pub fn write_elsewhere(&mut self, path: &str, value: &str, by: &str) -> u64 {
        let Some(secret) = self.secrets.get_mut(path) else {
            return 0;
        };
        let number = secret.current() + 1;
        secret.value = value.to_owned();
        secret.versions.push(Version {
            number,
            state: "active",
            by: by.to_owned(),
            at: now(),
        });
        let (kind, reference) = by.split_once(':').unwrap_or(("member", by));
        let (kind, reference) = (kind.to_owned(), reference.to_owned());
        self.record(
            path,
            "secret.write",
            "allowed",
            (&kind, &reference),
            "admin",
            "vault.secret.write",
            Some(number),
        );
        number
    }

    /// A workflow run asks to use the secret: allowed when a rule names who asked (the key's
    /// member has the role `admin`), the workflow and how the run started. Returns whether it
    /// was, and records it.
    pub fn use_secret(
        &mut self,
        path: &str,
        (kind, reference): (&str, &str),
        workflow_type: &str,
        origin: &str,
    ) -> bool {
        let Some(secret) = self.secrets.get(path) else {
            return false;
        };
        let names = |p: &Value| {
            (p["kind"] == kind && p["ref"] == reference)
                || (p["kind"] == "role" && p["ref"] == "admin" && reference == ME)
        };
        let matches = |glob: &Value| {
            glob.as_str().is_some_and(|g| match g.strip_suffix('*') {
                Some(prefix) => workflow_type.starts_with(prefix),
                None => g == workflow_type,
            })
        };
        let rule = secret.rules.iter().find(|r| {
            r["principals"]
                .as_array()
                .is_some_and(|a| a.iter().any(names))
                && r["consumers"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(matches))
                && r["origins"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|o| o == origin))
        });
        let (outcome, reason) = match rule {
            Some(r) => (
                "allowed",
                format!("rule {}", r["name"].as_str().unwrap_or("")),
            ),
            None if secret.rules.is_empty() => ("denied", "rule: no_rules".to_owned()),
            None => ("denied", "rule: principal_not_allowed".to_owned()),
        };
        let version = secret.current();
        self.record(
            path,
            "secret.use",
            outcome,
            (kind, reference),
            &reason,
            workflow_type,
            Some(version),
        );
        outcome == "allowed"
    }
}

pub struct FakeMcp {
    pub url: String,
    pub vault: Arc<Mutex<Vault>>,
}

impl FakeMcp {
    pub fn start() -> Self {
        Self::start_on("127.0.0.1:0")
    }

    pub fn start_on(address: &str) -> Self {
        let listener = TcpListener::bind(address).expect("bind 127.0.0.1");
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
        self.vault.lock().unwrap().insert(
            path,
            value,
            description,
            labels,
            "2026-12-18T14:47:53.185437+00:00",
        );
        self
    }

    /// Gives a seeded secret its access rules and usage binding.
    pub fn with_access(self, path: &str, rules: Value, usage: Value) -> Self {
        {
            let mut v = self.vault.lock().unwrap();
            let secret = v.secrets.get_mut(path).expect("seeded");
            secret.rules = rules.as_array().cloned().unwrap_or_default();
            secret.usage = (!usage.is_null()).then_some(usage);
        }
        self
    }

    /// Seeds an active saved workflow with these steps; `id` is its lineage's.
    pub fn with_workflow(self, id: &str, name: &str, about: &str, steps: &[&str]) -> Self {
        let orn = composition_orn(id);
        self.vault.lock().unwrap().compositions.push(json!({
            "composition_uuid": id,
            "lineage_uuid": id,
            "orn": orn,
            "orn_pinned": format!("{orn}@1"),
            "name": name,
            "description": about,
            "status": "active",
            "step_types": steps,
            "version": 1,
            "workflow_type": format!("virtual.{id}@1"),
        }));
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

/// The ORN a rule names the saved workflow `id` by.
pub fn composition_orn(id: &str) -> String {
    format!("orn:orkestia:composition:{ORG}:lineage/{id}")
}

/// RFC 3339, in UTC.
fn now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    format!(
        "{}T{:02}:{:02}:{:02}+00:00",
        date_of(secs),
        secs / 3600 % 24,
        secs / 60 % 60,
        secs % 60
    )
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
        let delay = vault.lock().unwrap().delay;
        thread::sleep(delay);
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
fn run(kind: &str, state: Value) -> Value {
    let mut r = fixture("list");
    r["workflow_type"] = json!(kind);
    r["state_data"] = state;
    r
}

fn failed(kind: &str, reason: &str, kind_name: &str) -> Value {
    let mut r = run(
        kind,
        json!({ "failure_reason": reason, "failure_type": kind_name, "failed_at_state": "pending" }),
    );
    r["state_name"] = json!("failed");
    r["terminal_status"] = json!("failed");
    r
}

/// The rules as the vault stores them, or why it refuses them.
fn check_rules(rules: &Value) -> Result<Vec<Value>, String> {
    let rules = rules.as_array().ok_or("rules: must be a list")?;
    let mut names = Vec::new();
    rules
        .iter()
        .map(|r| {
            let name = r["name"]
                .as_str()
                .filter(|n| !n.is_empty())
                .ok_or("rules: every rule needs a name")?;
            if names.contains(&name) {
                return Err(format!("rule {name}: the name is used twice"));
            }
            names.push(name);
            let list = |k: &str| r[k].as_array().is_some_and(|a| !a.is_empty());
            if !list("principals") {
                return Err(format!("rule {name}: principals must not be empty"));
            }
            if !list("consumers") {
                return Err(format!(
                    "rule {name}: consumers must list workflow-type globs (e.g. stripe.*) or \
                     composition ORNs"
                ));
            }
            let origins = ["manual", "schedule", "hook", "api", "agent", "end_user_app"];
            if !list("origins")
                || !r["origins"]
                    .as_array()
                    .is_some_and(|a| a.iter().all(|o| origins.iter().any(|k| o == k)))
            {
                return Err(format!(
                    "rule {name}: origins must be a non-empty subset of {}",
                    origins.join(", ")
                ));
            }
            let mut stored = r.clone();
            if let Some(map) = stored.as_object_mut() {
                map.entry("destinations").or_insert(json!([]));
                map.entry("limits").or_insert(json!({}));
            }
            Ok(stored)
        })
        .collect()
}

fn tool_result(v: &mut Vault, tool: &str, args: &Value) -> Value {
    if tool == "whoami" {
        let mut me = fixture("whoami");
        if let Some((organization, email)) = &v.signed_in {
            me["organization"]["name"] = json!(organization);
            me["email"] = json!(email);
        }
        return wrap(me);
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
    let not_found = || fixture("metadata-not-found");
    let out = match kind {
        "data.composition.list" => {
            if v.compositions_denied {
                return wrap(failed(kind, "VAULT_ACCESS_DENIED", "VaultAccessDenied"));
            }
            let count = v.compositions.len();
            run(
                kind,
                json!({
                    "compositions": v.compositions,
                    "count": count,
                    "total": count,
                    "offset": 0,
                    "has_more": false,
                    "next_cursor": null,
                }),
            )
        }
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
                        "current_version": s.current(),
                        "description": s.description,
                        "updated_at": s.versions.last().map(|v| v.at.clone()),
                    })
                })
                .collect();
            run(
                kind,
                json!({ "mount": "kv", "count": items.len(), "items": items }),
            )
        }
        "vault.secret.metadata.get" => match v.secrets.get(&path) {
            None => not_found(),
            Some(s) => {
                let mut m = fixture("metadata-rules");
                let sd = &mut m["state_data"];
                sd["path"] = json!(path);
                sd["description"] = json!(s.description);
                sd["custom_metadata"] = Value::Object(s.labels.clone());
                sd["current_version"] = json!(s.current());
                sd["rules"] = Value::Array(s.rules.clone());
                sd["usage"] = s.usage.clone().unwrap_or(Value::Null);
                sd["created_by"] = json!(s.versions.first().map(|v| v.by.clone()));
                sd["updated_by"] = json!(s.versions.last().map(|v| v.by.clone()));
                sd["versions"] = s
                    .versions
                    .iter()
                    .map(|v| {
                        json!({
                            "version": v.number,
                            "state": v.state,
                            "created_at": v.at,
                            "created_by": v.by,
                        })
                    })
                    .collect();
                m
            }
        },
        "vault.secret.write" => {
            let cas = data["cas"].as_u64();
            let current = v.secrets.get(&path).map(Secret::current);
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
                let secret = v.secrets.entry(path.clone()).or_default();
                secret.value = data["value"].as_str().unwrap_or("").to_owned();
                // Left out, the vault keeps what it had.
                if let Some(d) = data["description"].as_str() {
                    secret.description = d.to_owned();
                }
                if let Some(l) = data["custom_metadata"].as_object() {
                    secret.labels = l.clone();
                }
                secret.versions.push(Version {
                    number: next,
                    state: "active",
                    by: format!("member:{ME}"),
                    at: now(),
                });
                v.record(
                    &path,
                    "secret.write",
                    "allowed",
                    ("member", ME),
                    "admin",
                    kind,
                    Some(next),
                );
                let mut w = fixture("write-created");
                w["state_data"]["path"] = json!(path);
                w["state_data"]["version"] = json!(next);
                w["state_data"]["created"] = json!(current.is_none());
                w
            }
        }
        "vault.secret.metadata.delete" => match v.secrets.remove(&path) {
            None => not_found(),
            Some(s) => {
                let mut d = fixture("metadata-delete");
                d["state_data"]["path"] = json!(path);
                d["state_data"]["versions_removed"] = json!(s.versions.len());
                d
            }
        },
        "vault.secret.rules.set" => {
            if !v.secrets.contains_key(&path) {
                return wrap(not_found());
            }
            match check_rules(&data["rules"]) {
                Err(why) => {
                    v.record(
                        &path,
                        "secret.rules.set",
                        "error",
                        ("member", ME),
                        &format!("bad_request: {why}"),
                        kind,
                        None,
                    );
                    let mut out = fixture("rules-invalid");
                    out["state_data"]["path"] = json!(path);
                    out["state_data"]["failure_reason"] =
                        json!(format!("Validation failed: {why}"));
                    out
                }
                Ok(rules) => {
                    let count = rules.len();
                    if let Some(s) = v.secrets.get_mut(&path) {
                        s.rules = rules.clone();
                    }
                    v.record(
                        &path,
                        "secret.rules.set",
                        "allowed",
                        ("member", ME),
                        &format!("{count} rules"),
                        kind,
                        None,
                    );
                    let mut out = fixture("rules-set");
                    out["state_data"]["path"] = json!(path);
                    out["state_data"]["rules"] = Value::Array(rules);
                    out
                }
            }
        }
        "vault.secret.usage.set" => {
            let usage = data.get("usage").filter(|u| !u.is_null()).cloned();
            let Some(secret) = v.secrets.get_mut(&path) else {
                return wrap(not_found());
            };
            secret.usage = usage.clone();
            v.record(
                &path,
                "secret.usage.set",
                "allowed",
                ("member", ME),
                "usage set",
                kind,
                None,
            );
            let mut out = fixture("usage-set");
            out["state_data"]["path"] = json!(path);
            out["state_data"]["usage"] = usage.unwrap_or(Value::Null);
            out
        }
        "vault.audit.list" => {
            if v.audit_denied {
                return wrap(failed(kind, "VAULT_ACCESS_DENIED", "VaultAccessDenied"));
            }
            let limit = data["limit"].as_u64().unwrap_or(100) as usize;
            let events: Vec<Value> = v
                .audit
                .iter()
                .rev()
                .filter(|e| path.is_empty() || e["path"] == path.as_str())
                .take(limit)
                .cloned()
                .collect();
            let mut out = fixture("audit-list");
            out["state_data"]["count"] = json!(events.len());
            out["state_data"]["events"] = Value::Array(events);
            out
        }
        _ => json!({ "code": "WORKFLOW_NOT_FOUND", "error": "NotFound", "message": "unknown" }),
    };
    wrap(out)
}
