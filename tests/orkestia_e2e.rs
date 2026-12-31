#![forbid(unsafe_code)]
//! The Orkestia Vault against a fake MCP server on 127.0.0.1 (`support/fake_mcp.rs`): the
//! client on its own, then the whole window, headless: connect from Settings, list, allow use,
//! rotate, create, delete, switch to pass and back, disconnect.

mod support {
    pub mod fake_mcp;
}

use passgui::app_state::{AppState, ModalState};
use passgui::config::VaultKind;
use passgui::orkestia::access::{Grant, PrincipalKind};
use passgui::orkestia::client::{self, ApiKey, Client, Connection, SecretValue, SecretWrite};
use passgui::orkestia::state::{Activity, Confirm, OrkestiaDialog, Workflows};
use passgui::orkestia::{
    AccessChange, KeyStore, VaultError, VaultRequest, VaultResponse, handle_vault,
};
use passgui::ui::view;
use passgui::unlock::UnlockMode;
use passgui::vault::PassBackend;
use passgui::worker::WorkerRequest;
use rune::{Env, Key, Runtime, TextEdit};
use serde_json::{Value, json};
use support::fake_mcp::{FakeMcp, KEY, ME, ORG, composition_orn, fixture};
use tempfile::TempDir;

const GRAFANA: &str = "team/ops/grafana-admin";
const AWS: &str = "aws/prod/deploy";
const AGENT: &str = "0b9f2d11a7c34e5f9012ab34cd56ef78";

fn conn(server: &FakeMcp) -> Connection {
    Connection {
        url: server.url.clone(),
        ..Connection::default()
    }
}

fn client(server: &FakeMcp) -> Client {
    let mut c = Client::new(conn(server), ApiKey::new(KEY)).unwrap();
    c.initialize().unwrap();
    c
}

fn seeded() -> FakeMcp {
    FakeMcp::start()
        .with_secret(
            GRAFANA,
            "fake-grafana-pw",
            "Grafana admin login",
            json!({ "owner": "platform" }),
        )
        .with_secret(AWS, "fake-aws-token", "CI deploy role", json!({}))
}

fn write(path: &str, value: &str, cas: u64) -> SecretWrite {
    SecretWrite {
        path: path.into(),
        value: SecretValue::new(value),
        cas,
        description: "made in a test".into(),
        labels: vec![("owner".into(), "tests".into())],
    }
}

fn admin_grant() -> Grant {
    Grant {
        kind: PrincipalKind::Role,
        reference: "admin".into(),
        workflows: vec!["vault.http.request".into()],
        origins: vec!["manual".into()],
        release: false,
        hosts: vec!["api.example.org".into()],
        methods: vec!["GET".into(), "POST".into()],
        header: Some(("X-Key".into(), "{value}".into())),
    }
}

// --- The client -------------------------------------------------------------------------------

#[test]
fn client_lists_metadata_and_never_asks_for_a_value() {
    let server = seeded();
    let mut c = client(&server);
    let me = c.whoami().unwrap();
    assert_eq!(me.organization, ORG);
    assert_eq!(me.user, "ops-bot@example.invalid");

    let list = c.list().unwrap();
    let paths: Vec<_> = list.iter().map(|s| s.path.as_str()).collect();
    assert_eq!(paths, [AWS, GRAFANA]);
    assert_eq!(list[1].description, "Grafana admin login");
    assert!(list[1].updated_unix > 1_700_000_000);

    let detail = c.metadata(GRAFANA).unwrap();
    assert_eq!(detail.version, 1);
    assert_eq!(detail.label("owner"), Some("platform"));
    assert_eq!(detail.live_versions(), 1);
    assert!(detail.rules.is_empty());
    assert_eq!(detail.usage, None);

    assert_eq!(
        server.workflows(),
        ["vault.secret.list", "vault.secret.metadata.get"]
    );
    assert!(server.log().iter().all(|l| l.authorized));
}

#[test]
fn client_writes_the_value_as_given_with_check_and_set_and_deletes() {
    let server = seeded();
    let mut c = client(&server);
    let exact = "  -----BEGIN KEY-----\nabc\n-----END KEY-----\n";
    assert_eq!(c.write(&write("apps/new-token", exact, 0)).unwrap(), 1);
    assert_eq!(server.secret("apps/new-token").unwrap().value, exact);
    assert_eq!(
        c.write(&write("apps/new-token", "again", 0)).unwrap_err(),
        VaultError::Conflict,
        "cas 0 only creates"
    );
    assert_eq!(c.write(&write("apps/new-token", "v2", 1)).unwrap(), 2);
    assert_eq!(
        c.write(&write("apps/new-token", "stale", 1)).unwrap_err(),
        VaultError::Conflict
    );
    assert_eq!(server.secret("apps/new-token").unwrap().value, "v2");

    // An empty description and no labels clear them, instead of leaving the old ones.
    let cleared = SecretWrite {
        description: String::new(),
        labels: Vec::new(),
        ..write("apps/new-token", "v3", 2)
    };
    c.write(&cleared).unwrap();
    let stored = server.secret("apps/new-token").unwrap();
    assert!(stored.description.is_empty() && stored.labels.is_empty());

    // The value crosses the wire only in the write itself.
    assert!(
        server
            .log()
            .iter()
            .filter(|l| l.workflow == "vault.secret.write")
            .all(|l| l.data["value"].as_str().unwrap().ends_with("bytes>"))
    );
    assert_eq!(c.delete("apps/new-token").unwrap(), 3);
    assert_eq!(
        c.metadata("apps/new-token").unwrap_err(),
        VaultError::NotFound
    );
}

#[test]
fn client_changes_access_keeping_what_it_does_not_show() {
    let server = seeded().with_access(
        AWS,
        json!([{
            "name": "billing", "principals": [{ "kind": "role", "ref": "ops" }],
            "consumers": ["stripe.*"], "modes": ["broker"], "origins": ["manual"],
            "limits": { "per_hour": 200 }, "note": "kept"
        }]),
        json!({
            "allowed_hosts": ["old.example.org"], "methods": ["GET"], "extra": true,
            "placement": { "kind": "header", "name": "X-Key", "template": "{value}" }
        }),
    );
    let mut c = client(&server);
    let detail = c.metadata(AWS).unwrap();
    let grant = admin_grant();
    grant.check(&detail.rules).unwrap();
    let mut rules = detail.rules.clone();
    rules.push(grant.rule(&detail.rules));
    c.set_usage(AWS, &grant.usage(detail.usage.as_ref()).unwrap())
        .unwrap();
    c.set_rules(AWS, &rules).unwrap();

    let stored = server.secret(AWS).unwrap();
    assert_eq!(stored.rules[0]["note"], "kept");
    assert_eq!(stored.rules[0]["limits"]["per_hour"], 200);
    assert_eq!(stored.rules[1]["name"], "role-admin");
    assert_eq!(stored.rules[1]["modes"], json!(["broker"]));
    let usage = stored.usage.unwrap();
    assert_eq!(usage["allowed_hosts"], json!(["api.example.org"]));
    assert_eq!(usage["methods"], json!(["GET", "POST"]));
    assert_eq!(usage["extra"], true);

    // A refusal comes back with the vault's reason.
    let no_consumers = [json!({
        "name": "x", "principals": [{ "kind": "role", "ref": "admin" }], "origins": ["manual"]
    })];
    match c.set_rules(AWS, &no_consumers) {
        Err(VaultError::Invalid(why)) => assert!(why.starts_with("rule x: consumers"), "{why}"),
        other => panic!("{other:?}"),
    }
    c.set_usage(AWS, &Value::Null).unwrap();
    assert_eq!(server.secret(AWS).unwrap().usage, None);
}

#[test]
fn a_change_reviewed_against_older_access_is_not_written() {
    let server = seeded();
    let keys = KeyStore::memory();
    let conn = Connection {
        organization: ORG.into(),
        ..conn(&server)
    };
    keys.save(&conn.account(), &ApiKey::new(KEY)).unwrap();
    let mut open = None;
    handle_vault(&keys, &mut open, VaultRequest::Open(conn));

    let grant = admin_grant();
    // Someone else changed the rules since they were read.
    server
        .vault
        .lock()
        .unwrap()
        .secrets
        .get_mut(AWS)
        .unwrap()
        .rules = vec![grant.rule(&[])];
    let response = handle_vault(
        &keys,
        &mut open,
        VaultRequest::SetAccess(Box::new(AccessChange {
            path: AWS.into(),
            seen_rules: Vec::new(),
            seen_usage: None,
            rules: Some(vec![grant.rule(&[])]),
            usage: grant.usage(None),
        })),
    );
    let VaultResponse::AccessSet { result, latest, .. } = response else {
        panic!("{response:?}");
    };
    assert_eq!(result, Err(VaultError::AccessChanged));
    assert_eq!(latest.unwrap().rules.len(), 1);
    assert!(
        !server
            .workflows()
            .iter()
            .any(|w| w.ends_with(".rules.set") || w.ends_with(".usage.set"))
    );
}

#[test]
fn client_reads_the_audit_log_of_its_mount() {
    let server = seeded();
    {
        // The events the real vault answered with, moved to a seeded path.
        let mut v = server.vault.lock().unwrap();
        let mut events = fixture("audit-list")["state_data"]["events"]
            .as_array()
            .unwrap()
            .clone();
        events.reverse();
        for e in &mut events {
            e["path"] = json!(AWS);
        }
        let mut other = events[0].clone();
        other["mount"] = json!("another");
        v.audit = events;
        v.audit.push(other);
    }
    let mut c = client(&server);
    let events = c.activity(AWS).unwrap();
    assert_eq!(events.len(), 7, "the other mount's event is left out");
    let refused = &events[0];
    assert_eq!(refused.operation, "secret.use");
    assert_eq!(refused.outcome, "denied");
    assert_eq!(refused.reason, "rule: principal_not_allowed");
    assert_eq!(refused.workflow_type, "vault.http.request");
    // The fixture's (redacted) member.
    assert_eq!(refused.principal_ref, "0000000000000000000000000000f0f2");
    let sent = server.log().pop().unwrap();
    assert_eq!(sent.data["path"], AWS);
    assert!(sent.data.get("mount").is_none());

    server.vault.lock().unwrap().audit_denied = true;
    assert_eq!(c.activity(AWS).unwrap_err(), VaultError::AccessDenied);
}

#[test]
fn client_refuses_a_wrong_key_without_echoing_it() {
    let server = seeded();
    let mut c = Client::new(conn(&server), ApiKey::new("ork_wrong_key_zzzz")).unwrap();
    let err = c.initialize().unwrap_err();
    assert_eq!(err, VaultError::Unauthorized);
    assert!(!err.to_string().contains("zzzz"));
}

#[test]
fn client_reads_plain_json_answers_too() {
    let server = seeded();
    server.vault.lock().unwrap().plain_json = true;
    let mut c = client(&server);
    assert_eq!(c.list().unwrap().len(), 2);
}

#[test]
fn client_scopes_runs_to_the_organization_and_mount() {
    let server = seeded();
    let mut c = Client::new(
        Connection {
            organization: "ffffffffffffffffffffffffffffffff".into(),
            ..conn(&server)
        },
        ApiKey::new(KEY),
    )
    .unwrap();
    c.initialize().unwrap();
    assert!(matches!(c.list(), Err(VaultError::Refused(_))));

    let mut c = Client::new(
        Connection {
            organization: ORG.into(),
            mount: "secret".into(),
            ..conn(&server)
        },
        ApiKey::new(KEY),
    )
    .unwrap();
    c.initialize().unwrap();
    let err = c.list().unwrap_err();
    assert_eq!(err, VaultError::Refused("ValidationError".into()));

    let mut c = Client::new(
        Connection {
            organization: ORG.into(),
            prefix: "team/".into(),
            ..conn(&server)
        },
        ApiKey::new(KEY),
    )
    .unwrap();
    c.initialize().unwrap();
    let list = c.list().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(server.log().last().unwrap().data["prefix"], "team/");
}

#[test]
fn client_never_sends_the_key_over_plain_http_or_to_a_dead_server() {
    let remote = Connection {
        url: "http://vault.example.org/mcp".into(),
        ..Connection::default()
    };
    assert!(matches!(
        Client::new(remote, ApiKey::new(KEY)),
        Err(VaultError::InvalidUrl(_))
    ));
    let dead = Connection {
        url: "http://127.0.0.1:9/mcp".into(),
        ..Connection::default()
    };
    let mut c =
        Client::with_timeout(dead, ApiKey::new(KEY), std::time::Duration::from_secs(3)).unwrap();
    assert!(matches!(
        c.initialize(),
        Err(VaultError::Network | VaultError::Timeout)
    ));
    assert!(client::check_url(client::DEFAULT_URL).is_ok());
}

// --- The window -----------------------------------------------------------------------------

/// The window on a pass store with one entry, without a worker (requests run in place), API keys
/// kept in memory.
fn window() -> (TempDir, Runtime<AppState>) {
    let root = TempDir::new().unwrap();
    let store = root.path().join("store");
    std::fs::create_dir_all(store.join("web")).unwrap();
    std::fs::write(store.join(".gpg-id"), "ui-test@example.invalid\n").unwrap();
    // Only listed, never decrypted.
    std::fs::write(store.join("web/example.org.gpg"), b"not a real message").unwrap();
    let mut state = AppState::new(PassBackend::new(store, None), None, None);
    state.onboarding = None;
    let env = Env {
        system_dark: true,
        scale: 1.0,
    };
    // Tall enough that nothing on the screens or dialogs needs scrolling.
    let mut rt = Runtime::new(state, view, (1160.0, 1600.0), env);
    rt.frame(0.0);
    (root, rt)
}

fn frames(rt: &mut Runtime<AppState>) {
    rt.frame(1.0 / 60.0);
    rt.frame(1.0);
}

fn tap(rt: &mut Runtime<AppState>, key: &str) {
    rt.frame(0.0);
    let (x, y) = rt
        .find(key)
        .unwrap_or_else(|| panic!("'{key}' not found in the view"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    frames(rt);
}

fn shown(rt: &mut Runtime<AppState>, key: &str) -> bool {
    rt.frame(1.0);
    rt.find(key).is_some()
}

fn type_into(rt: &mut Runtime<AppState>, key: &str, text: &str) {
    tap(rt, key);
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            rt.key(Key::Enter.into());
        }
        if !line.is_empty() {
            rt.key(Key::Text(line.to_owned()).into());
        }
    }
    rt.frame(1.0 / 60.0);
}

/// Opens "Advanced" and replaces the server's address in the connection form.
fn set_server(rt: &mut Runtime<AppState>, url: &str) {
    if !rt.state.orkestia.form.advanced {
        tap(rt, "orkestia-advanced");
    }
    rt.update(|s, _| s.orkestia.form.url = TextEdit::new(""));
    type_into(rt, "orkestia-url", url);
}

fn set_key(rt: &mut Runtime<AppState>, key: &str) {
    rt.update(|s, _| s.orkestia.form.key = TextEdit::new("").secure());
    type_into(rt, "orkestia-key", key);
}

/// Connects from Settings' dialog, without clicking through it.
fn connect(rt: &mut Runtime<AppState>, server: &FakeMcp) {
    let url = server.url.clone();
    rt.update(move |s, _| {
        s.open_orkestia_dialog();
        s.orkestia.form.url = TextEdit::new(&url);
        s.orkestia.form.key = TextEdit::new(KEY).secure();
        s.orkestia_connect();
    });
    frames(rt);
    assert!(rt.state.is_orkestia());
}

fn keys(rt: &Runtime<AppState>) -> KeyStore {
    rt.state.sync_backend.as_ref().unwrap().keys.clone()
}

fn row(path: &str) -> String {
    format!("secret:{path}")
}

#[test]
fn headless_connect_from_settings() {
    let server = seeded();
    let (_root, mut rt) = window();
    assert!(
        !shown(&mut rt, "vault-selector"),
        "nothing to switch to yet"
    );

    tap(&mut rt, "open-settings-btn");
    tap(&mut rt, "settings-orkestia-connect-btn");
    assert!(matches!(
        rt.state.orkestia_dialog(),
        Some(OrkestiaDialog::Connect)
    ));
    assert!(
        !shown(&mut rt, "orkestia-url"),
        "only the API key is asked for"
    );

    // A plain-http address elsewhere is refused before anything is sent.
    set_server(&mut rt, "http://vault.example.org/mcp");
    tap(&mut rt, "orkestia-test-btn");
    let error = rt.state.orkestia.form.error.clone().unwrap();
    assert!(error.contains("https"), "{error}");
    assert!(server.log().is_empty());

    // A wrong key: refused, and nothing saved.
    set_server(&mut rt, &server.url);
    set_key(&mut rt, "ork_wrong");
    tap(&mut rt, "orkestia-test-btn");
    assert_eq!(
        rt.state.orkestia.form.error.as_deref(),
        Some("The Orkestia Vault refused this API key.")
    );
    assert!(keys(&rt).is_empty());

    // The right key: the test reports who it is and what it sees, and saves nothing yet.
    set_key(&mut rt, KEY);
    tap(&mut rt, "orkestia-test-btn");
    let report = rt.state.orkestia.form.report.clone().expect("a report");
    assert_eq!(report.identity.organization, ORG);
    assert_eq!(report.secrets, 2);
    assert!(shown(&mut rt, "orkestia-report"));
    assert!(keys(&rt).is_empty());

    // Connect: the key goes to the keyring (never config.json) and the vault opens.
    tap(&mut rt, "orkestia-connect-btn");
    assert_eq!(rt.state.vault_kind, VaultKind::Orkestia);
    assert_eq!(rt.state.config.vault, VaultKind::Orkestia);
    assert_eq!(rt.state.config.orkestia_name, "Example Org");
    let saved = rt.state.config.orkestia.clone().unwrap();
    assert_eq!(saved.organization, ORG);
    assert_eq!(
        keys(&rt).load(&saved.account()).unwrap().unwrap().as_str(),
        KEY
    );
    assert_eq!(
        rt.state.orkestia.form.key.text, "",
        "the typed key is wiped"
    );
    assert!(
        !serde_json::to_string(&rt.state.config)
            .unwrap()
            .contains(KEY)
    );
    assert!(rt.state.modal.is_none());
    for key in [
        &row(GRAFANA),
        &row(AWS),
        "folder:team/ops",
        "orkestia-card",
        "vault-selector",
    ] {
        assert!(shown(&mut rt, key), "{key}");
    }
    assert!(!shown(&mut rt, "deep-search-btn"));
    assert!(!shown(&mut rt, "lock-vault-btn"));
}

#[test]
fn headless_allow_use_rotate_create_and_delete() {
    let server = seeded();
    let (_root, mut rt) = window();
    connect(&mut rt, &server);

    // Nobody can use it yet, and nothing has happened to it.
    tap(&mut rt, &row(GRAFANA));
    assert_eq!(
        rt.state.orkestia.secret.as_ref().unwrap().description,
        "Grafana admin login"
    );
    for key in [
        "detail-title",
        "orkestia-nobody",
        "orkestia-version-1",
        "orkestia-activity-empty",
    ] {
        assert!(shown(&mut rt, key), "{key}");
    }

    // Allow use: the form, its review, then the binding and the rule.
    tap(&mut rt, "orkestia-allow-use");
    type_into(&mut rt, "orkestia-hosts", "https://API.example.org");
    tap(&mut rt, "orkestia-review");
    assert!(
        matches!(rt.state.orkestia_dialog(), Some(OrkestiaDialog::Access(f)) if f.error.is_some() && !f.review),
        "who is missing"
    );
    // A pressed footer button leaves the field being typed in focused too: the dialog would
    // otherwise give it to its first field, and scroll there under the pointer.
    rt.key(Key::Text("/v1".to_owned()).into());
    frames(&mut rt);
    assert!(matches!(
        rt.state.orkestia_dialog(),
        Some(OrkestiaDialog::Access(f))
            if f.hosts.text == "https://API.example.org/v1" && f.reference.text.is_empty()
    ));
    // So does a pressed choice. Workflows are picked, never typed.
    tap(&mut rt, "orkestia-method-PUT");
    tap(&mut rt, "orkestia-method-PUT");
    tap(&mut rt, "orkestia-workflow-vault.http.request");
    rt.key(Key::Text("?v".to_owned()).into());
    frames(&mut rt);
    assert!(matches!(
        rt.state.orkestia_dialog(),
        Some(OrkestiaDialog::Access(f))
            if f.hosts.text == "https://API.example.org/v1?v"
                && f.workflows == ["vault.http.request"]
    ));
    type_into(&mut rt, "orkestia-reference", "admin");
    tap(&mut rt, "orkestia-review");
    assert!(shown(&mut rt, "orkestia-review-rows"));
    assert!(server.secret(GRAFANA).unwrap().rules.is_empty(), "not yet");
    tap(&mut rt, "orkestia-apply");
    assert!(rt.state.modal.is_none());
    let stored = server.secret(GRAFANA).unwrap();
    assert_eq!(
        stored.rules,
        [json!({
            "name": "role-admin",
            "principals": [{ "kind": "role", "ref": "admin" }],
            "consumers": ["vault.http.request"],
            "modes": ["broker"],
            "origins": ["manual", "schedule"],
            "destinations": [],
            "limits": {}
        })]
    );
    assert_eq!(
        stored.usage,
        Some(json!({
            "allowed_hosts": ["api.example.org"],
            "methods": ["GET"],
            "placement": { "kind": "header", "name": "Authorization", "template": "Bearer {value}" }
        }))
    );
    let workflows = server.workflows();
    let position = |kind: &str| workflows.iter().position(|w| w == kind).unwrap();
    assert!(position("vault.secret.usage.set") < position("vault.secret.rules.set"));
    assert!(shown(&mut rt, "orkestia-rule-0"));
    assert!(!shown(&mut rt, "orkestia-nobody"));

    // What workflows did with it shows in its activity.
    {
        let mut v = server.vault.lock().unwrap();
        assert!(v.use_secret(GRAFANA, ("member", ME), "vault.http.request", "manual"));
        assert!(!v.use_secret(GRAFANA, ("agent", AGENT), "vault.http.request", "agent"));
    }
    tap(&mut rt, "orkestia-list-refresh");
    let events = rt.state.orkestia.activity.events().to_vec();
    assert_eq!(events[0].outcome, "denied");
    assert_eq!(events[1].outcome, "allowed");
    assert!(shown(&mut rt, "orkestia-event-0"));

    // Rotate: the value exactly as typed, over the version on screen.
    tap(&mut rt, "orkestia-rotate");
    type_into(&mut rt, "orkestia-value", "  line one\nline two \n");
    assert!(shown(&mut rt, "orkestia-whitespace"));
    tap(&mut rt, "orkestia-save");
    let stored = server.secret(GRAFANA).unwrap();
    assert_eq!(stored.value, "  line one\nline two \n");
    assert_eq!(stored.current(), 2);
    assert_eq!(stored.description, "Grafana admin login");
    assert_eq!(stored.labels["owner"], "platform");
    assert_eq!(stored.rules.len(), 1, "access survives a new version");
    assert!(rt.state.modal.is_none());
    assert!(shown(&mut rt, "orkestia-version-2"));

    // New secret: cas 0, and an existing path isn't overwritten.
    tap(&mut rt, "orkestia-new-btn");
    type_into(&mut rt, "orkestia-path", AWS);
    type_into(&mut rt, "orkestia-value", "overwrite");
    tap(&mut rt, "orkestia-save");
    assert!(
        matches!(rt.state.orkestia_dialog(), Some(OrkestiaDialog::Editor(e))
            if e.error.as_deref() == Some("A secret already exists at that path."))
    );
    assert_eq!(server.secret(AWS).unwrap().value, "fake-aws-token");
    tap(&mut rt, "orkestia-editor-cancel");
    tap(&mut rt, "orkestia-new-btn");
    type_into(&mut rt, "orkestia-path", "apps/new-token");
    tap(&mut rt, "orkestia-generate");
    tap(&mut rt, "orkestia-show-value");
    let generated = match rt.state.orkestia_dialog() {
        Some(OrkestiaDialog::Editor(e)) => e.value.text.clone(),
        _ => panic!("the editor is up"),
    };
    assert!(!generated.is_empty());
    tap(&mut rt, "orkestia-save");
    assert_eq!(server.secret("apps/new-token").unwrap().value, generated);
    assert_eq!(
        rt.state.orkestia.selected.as_deref(),
        Some("apps/new-token")
    );
    assert!(shown(&mut rt, &row("apps/new-token")));
    assert!(shown(&mut rt, "orkestia-nobody"));

    // Removing the only rule asks first.
    tap(&mut rt, &row(GRAFANA));
    tap(&mut rt, "orkestia-remove-rule-0");
    assert!(matches!(
        rt.state.orkestia_dialog(),
        Some(OrkestiaDialog::Confirm(c)) if matches!(c.what, Confirm::RemoveRule { .. })
    ));
    assert_eq!(server.secret(GRAFANA).unwrap().rules.len(), 1);
    tap(&mut rt, "orkestia-confirm");
    assert!(server.secret(GRAFANA).unwrap().rules.is_empty());
    assert!(shown(&mut rt, "orkestia-nobody"));

    // Delete asks first, then removes every version.
    tap(&mut rt, &row(AWS));
    tap(&mut rt, "orkestia-delete");
    assert!(server.secret(AWS).is_some());
    tap(&mut rt, "orkestia-confirm");
    assert!(server.secret(AWS).is_none());
    assert!(!shown(&mut rt, &row(AWS)));
    assert!(rt.state.orkestia.selected.is_none());
}

#[test]
fn headless_rotation_over_a_version_written_meanwhile_is_refused() {
    let server = seeded();
    let (_root, mut rt) = window();
    connect(&mut rt, &server);
    // With labels and without, since a reload refreshes them.
    for path in [GRAFANA, AWS] {
        tap(&mut rt, &row(path));
        tap(&mut rt, "orkestia-rotate");
        type_into(&mut rt, "orkestia-value", "fake-mine");
        server.vault.lock().unwrap().write_elsewhere(
            path,
            "fake-theirs",
            &format!("agent:{AGENT}"),
        );
        // The list and the secret are read again while the editor is up.
        rt.update(|s, _| s.orkestia_refresh());
        assert_eq!(rt.state.orkestia.secret.as_ref().unwrap().version, 2);

        tap(&mut rt, "orkestia-save");
        assert_eq!(server.secret(path).unwrap().value, "fake-theirs");
        let notice = match rt.state.orkestia_dialog() {
            Some(OrkestiaDialog::Editor(e)) => e.notice.clone().expect("a notice"),
            _ => panic!("the editor stays up"),
        };
        assert!(
            notice.starts_with("Version 2 was written by agent 0b9f2d11"),
            "{notice}"
        );
        assert!(shown(&mut rt, "orkestia-editor-notice"));

        // Saving again, now knowing, writes over it.
        tap(&mut rt, "orkestia-save");
        let stored = server.secret(path).unwrap();
        assert_eq!(stored.value, "fake-mine");
        assert_eq!(stored.current(), 3);
        assert!(rt.state.modal.is_none());
    }
}

const INVOICES: &str = "aaaa1111bbbb2222cccc3333dddd4444";
const TRIAGE: &str = "eeee5555ffff6666aaaa7777bbbb8888";

#[test]
fn headless_saved_workflows_are_picked_by_name() {
    let server = seeded()
        .with_workflow(
            INVOICES,
            "Nightly invoices",
            "Charges the day's open invoices. A failed charge is retried once.",
            &["control.time.now", "vault.http.request"],
        )
        .with_workflow(
            TRIAGE,
            "Triage tickets",
            "Labels new tickets.",
            &["email.message.list"],
        );
    let (_root, mut rt) = window();
    connect(&mut rt, &server);
    tap(&mut rt, &row(GRAFANA));
    assert!(
        !server.workflows().contains(&"data.composition.list".into()),
        "read only when names are needed"
    );

    tap(&mut rt, "orkestia-allow-use");
    let invoices = composition_orn(INVOICES);
    let pick = format!("orkestia-workflow-{invoices}");
    assert!(shown(&mut rt, &pick));
    let triage = format!("orkestia-workflow-{}", composition_orn(TRIAGE));
    assert!(!shown(&mut rt, &triage), "no step of it uses a secret");
    tap(&mut rt, &pick);
    type_into(&mut rt, "orkestia-reference", "admin");
    tap(&mut rt, "orkestia-review");
    tap(&mut rt, "orkestia-apply");

    // The rule holds the ORN; people read the name.
    let rules = server.secret(GRAFANA).unwrap().rules;
    assert_eq!(rules[0]["consumers"], json!([invoices]));
    let rule = &rt.state.orkestia.secret.as_ref().unwrap().parsed_rules()[0];
    assert_eq!(
        rule.through(rt.state.orkestia.workflows.list()),
        "Nightly invoices"
    );
    let sent = server
        .log()
        .into_iter()
        .find(|l| l.workflow == "data.composition.list")
        .unwrap();
    assert_eq!(sent.data["heads_only"], true);
    assert_eq!(sent.data["statuses"], json!(["active"]));
    assert_eq!(sent.data.get("mount"), None, "it takes none");
}

#[test]
fn headless_saved_workflows_that_cannot_be_listed_leave_the_actions() {
    let server = seeded();
    server.vault.lock().unwrap().compositions_denied = true;
    let (_root, mut rt) = window();
    connect(&mut rt, &server);
    tap(&mut rt, &row(GRAFANA));
    tap(&mut rt, "orkestia-allow-use");
    assert_eq!(
        rt.state.orkestia.workflows,
        Workflows::Unavailable("This API key can't list your saved workflows.".into())
    );
    assert!(shown(&mut rt, "orkestia-workflow-vault.http.request"));
}

/// What's wrong with a form sits by its buttons, not at the end of a form that scrolls.
#[test]
fn headless_a_form_error_is_on_screen_in_the_smallest_window() {
    let server = seeded();
    let (_root, mut rt) = window();
    connect(&mut rt, &server);
    tap(&mut rt, &row(GRAFANA));
    rt.set_viewport((480.0, 440.0), 1.0);
    rt.update(|s, _| s.orkestia_allow_use());
    frames(&mut rt);
    tap(&mut rt, "orkestia-review"); // nothing picked
    let ([_, y, _, h], _) = rt.presented("orkestia-error-1").expect("an error");
    assert!(y >= 0.0 && y + h <= 440.0, "off screen: {y}..{}", y + h);
}

#[test]
fn headless_an_unreadable_audit_log_is_explained() {
    let server = seeded();
    server.vault.lock().unwrap().audit_denied = true;
    let (_root, mut rt) = window();
    connect(&mut rt, &server);
    tap(&mut rt, &row(AWS));
    assert_eq!(
        rt.state.orkestia.activity,
        Activity::Unavailable("This API key can't read the vault's audit log.".into())
    );
    assert!(shown(&mut rt, "orkestia-activity-unavailable"));
    assert!(shown(&mut rt, "orkestia-version-1"), "the rest is there");
}

#[test]
fn headless_switching_and_disconnecting() {
    let server = seeded();
    let (_root, mut rt) = window();
    connect(&mut rt, &server);
    tap(&mut rt, &row(AWS));

    tap(&mut rt, "vault-pass");
    assert_eq!(rt.state.vault_kind, VaultKind::Pass);
    assert_eq!(rt.state.config.vault, VaultKind::Pass);
    assert!(shown(&mut rt, "entry:web/example.org"));
    assert!(!shown(&mut rt, &row(AWS)));

    // Back: the vault is still open, on the same secret, and read again.
    let before = server.workflows().len();
    tap(&mut rt, "vault-orkestia");
    assert_eq!(rt.state.vault_kind, VaultKind::Orkestia);
    assert_eq!(rt.state.orkestia.selected.as_deref(), Some(AWS));
    assert!(server.workflows().len() > before);
    assert!(shown(&mut rt, &row(AWS)));

    tap(&mut rt, "open-settings-btn");
    tap(&mut rt, "settings-orkestia-edit-btn");
    tap(&mut rt, "orkestia-disconnect-btn");
    assert_eq!(rt.state.vault_kind, VaultKind::Pass);
    assert!(rt.state.config.orkestia.is_none());
    assert!(keys(&rt).is_empty(), "the key is gone from the keyring");
    rt.update(|s, _| s.modal = None);
    assert!(!shown(&mut rt, "vault-selector"));
    assert!(shown(&mut rt, "entry:web/example.org"));
}

#[test]
fn the_pass_lock_covers_the_vault_screen_only_when_pass_needs_it() {
    let server = seeded();
    let (_root, mut rt) = window();
    connect(&mut rt, &server);
    tap(&mut rt, &row(GRAFANA));
    tap(&mut rt, "orkestia-rotate");
    type_into(&mut rt, "orkestia-value", "fake-half-typed");

    // Locking wipes the dialog and what was typed; the vault's screen stays.
    rt.update(|s, tx| {
        s.unlock.mode = UnlockMode::Passphrase;
        s.lock_vault(Some(tx));
    });
    assert!(rt.state.modal.is_none());
    assert!(rt.state.lock.is_some() && !rt.state.lock_covers());
    assert!(!shown(&mut rt, "lock-screen"));
    assert!(shown(&mut rt, &row(GRAFANA)));

    // Something of the pass store needs the passphrase: now the lock screen comes up.
    rt.update(|s, _| {
        s.unlock.mode = UnlockMode::Passphrase;
        s.request_decrypt(WorkerRequest::QuickCopyPassword {
            path: "web/example.org".into(),
        });
    });
    assert!(rt.state.lock_covers());
    assert!(shown(&mut rt, "lock-screen"));
    assert!(!shown(&mut rt, &row(GRAFANA)));
    assert!(
        !rt.accessibility_json()
            .to_string()
            .contains("grafana-admin")
    );
}

#[test]
fn with_the_vault_on_screen_the_browser_and_the_tray_still_work_on_pass() {
    use passgui::browser::protocol::{Envelope, Outbox};
    let server = seeded();
    let (_root, mut rt) = window();
    connect(&mut rt, &server);
    let (tx, rx) = std::sync::mpsc::channel();
    let ask = |rt: &mut Runtime<AppState>, request: Value| {
        let envelope: Envelope = serde_json::from_value(request).unwrap();
        let out = Outbox {
            conn: 1,
            tx: tx.clone(),
        };
        rt.update(move |s, _| s.handle_browser_request(envelope, out));
        rx.recv_timeout(std::time::Duration::from_secs(5))
            .expect("an answer")
            .to_string()
    };
    let status = ask(&mut rt, json!({ "id": 1, "type": "status" }));
    assert!(status.contains("\"entries\":1"), "{status}");
    let logins = ask(
        &mut rt,
        json!({ "id": 2, "type": "list_logins", "url": "https://example.org/sign-in" }),
    );
    assert!(logins.contains("web/example.org"), "{logins}");

    // A recent entry picked in the tray is asked of pass, never of the vault.
    let sent = server.log().len();
    rt.update(|s, _| {
        s.request_decrypt(WorkerRequest::QuickCopyPassword {
            path: "web/example.org".into(),
        })
    });
    assert_eq!(server.log().len(), sent);
    let toast = rt.state.toast.as_ref().expect("pass answered");
    assert!(
        toast.message.starts_with("Copy failed"),
        "{}",
        toast.message
    );
}

#[test]
fn a_vault_without_its_key_asks_for_it() {
    let server = seeded();
    let (_root, mut rt) = window();
    let c = Connection {
        organization: ORG.into(),
        ..conn(&server)
    };
    rt.update(move |s, _| {
        s.config.orkestia = Some(c.clone());
        s.open_orkestia(c);
    });
    rt.frame(1.0);
    assert!(rt.state.orkestia.error.is_some());
    assert!(matches!(
        rt.state.modal,
        Some(ModalState::Orkestia(ref d)) if matches!(**d, OrkestiaDialog::Connect)
    ));
    assert!(server.log().is_empty(), "nothing is sent without a key");
}

#[test]
fn onboarding_offers_the_orkestia_vault() {
    let server = seeded();
    let (_root, mut rt) = window();
    rt.update(|s, _| {
        s.open_onboarding(false);
        // Past the install step on a computer without pass: the Orkestia Vault doesn't need it.
        s.onboarding_go(passgui::onboarding::Step::Welcome);
    });
    // The welcome cards rise in after the onboarding opens; they take presses once in place.
    rt.frame(1.0);
    rt.frame(3.0);
    tap(&mut rt, "onb-choice-orkestia");
    assert_eq!(
        rt.state.onboarding.as_deref().map(|o| o.step),
        Some(passgui::onboarding::Step::Orkestia)
    );
    rt.frame(3.0);
    set_server(&mut rt, &server.url);
    set_key(&mut rt, KEY);
    tap(&mut rt, "onb-orkestia-connect");
    assert!(rt.state.onboarding.is_none());
    assert_eq!(rt.state.vault_kind, VaultKind::Orkestia);
    assert_eq!(rt.state.orkestia.secrets.len(), 2);
}
