#![forbid(unsafe_code)]
//! The Orkestia Vault against a fake MCP server on 127.0.0.1 (`support/fake_mcp.rs`): the
//! client on its own, then the whole window, headless: connect from Settings, list, open a
//! sealed secret, write a new version, delete one, disconnect.

mod support {
    pub mod fake_mcp;
}

use passgui::app_state::EditorModal;
use passgui::app_state::{AppState, ModalState};
use passgui::config::VaultKind;
use passgui::orkestia::client::{self, ApiKey, Client, Connection, SecretValue, SecretWrite};
use passgui::orkestia::{KeyStore, VaultError};
use passgui::ui::view;
use passgui::vault::PassBackend;
use rune::{Env, Key, Runtime, TextEdit};
use serde_json::json;
use support::fake_mcp::{FakeMcp, KEY, ORG};
use tempfile::TempDir;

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
            "team/ops/grafana-admin",
            "fake-grafana-pw\nlogin: admin@example.invalid\n",
            "Grafana admin login",
            json!({ "username": "admin@example.invalid" }),
        )
        .with_secret(
            "aws/prod/deploy",
            "fake-aws-token",
            "CI deploy role",
            json!({}),
        )
}

#[test]
fn client_lists_metadata_and_never_asks_for_a_value_to_list() {
    let server = seeded();
    let mut c = client(&server);
    let me = c.whoami().unwrap();
    assert_eq!(me.organization, ORG);
    assert_eq!(me.user, "ops-bot@example.invalid");

    let list = c.list().unwrap();
    let paths: Vec<_> = list.iter().map(|s| s.path.as_str()).collect();
    assert_eq!(paths, ["aws/prod/deploy", "team/ops/grafana-admin"]);
    assert_eq!(list[1].description, "Grafana admin login");
    assert!(list[1].updated_unix > 1_700_000_000);

    let detail = c.metadata("team/ops/grafana-admin").unwrap();
    assert_eq!(detail.version, 1);
    assert_eq!(detail.label("username"), Some("admin@example.invalid"));
    assert_eq!(detail.live_versions(), 1);

    assert_eq!(
        server.workflows(),
        ["vault.secret.list", "vault.secret.metadata.get"],
        "listing and metadata only: no read"
    );
    assert!(server.log().iter().all(|l| l.authorized));
}

#[test]
fn client_reports_a_sealed_value_and_reads_one_the_vault_releases() {
    let server = seeded();
    let mut c = client(&server);
    assert_eq!(
        c.reveal("aws/prod/deploy").unwrap_err(),
        VaultError::Sealed,
        "WORKFLOW_NOT_FEATURED, as the real server answers"
    );
    server.vault.lock().unwrap().releases_values = true;
    let value = c.reveal("aws/prod/deploy").unwrap();
    assert_eq!(value.as_str(), "fake-aws-token");
    assert_eq!(format!("{value:?}"), "SecretValue(..)");
}

#[test]
fn client_writes_with_check_and_set_and_deletes() {
    let server = seeded();
    let mut c = client(&server);
    let w = |path: &str, value: &str, cas: u64| SecretWrite {
        path: path.into(),
        value: SecretValue::new(value),
        cas,
        description: "made in a test".into(),
        labels: vec![("username".into(), "bot@example.invalid".into())],
    };
    assert_eq!(c.write(&w("apps/new-token", "v1", 0)).unwrap(), 1);
    assert_eq!(
        c.write(&w("apps/new-token", "again", 0)).unwrap_err(),
        VaultError::Conflict,
        "cas 0 only creates"
    );
    assert_eq!(c.write(&w("apps/new-token", "v2", 1)).unwrap(), 2);
    assert_eq!(
        c.write(&w("apps/new-token", "stale", 1)).unwrap_err(),
        VaultError::Conflict
    );
    let stored = server.secret("apps/new-token").unwrap();
    assert_eq!(stored.value, "v2");
    assert_eq!(stored.labels["username"], "bot@example.invalid");
    // The value crosses the wire only in the write itself.
    let writes: Vec<_> = server
        .log()
        .into_iter()
        .filter(|l| l.workflow == "vault.secret.write")
        .collect();
    assert!(
        writes
            .iter()
            .all(|l| l.data["value"].as_str().unwrap().ends_with("bytes>"))
    );

    assert_eq!(c.delete("apps/new-token").unwrap(), 2);
    assert_eq!(
        c.metadata("apps/new-token").unwrap_err(),
        VaultError::NotFound
    );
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

/// The window on an empty pass store, without a worker (requests run in place), API keys kept
/// in memory.
fn window() -> (TempDir, Runtime<AppState>) {
    let root = TempDir::new().unwrap();
    let store = root.path().join("store");
    std::fs::create_dir_all(&store).unwrap();
    std::fs::write(store.join(".gpg-id"), "ui-test@example.invalid\n").unwrap();
    let mut state = AppState::new(PassBackend::new(store, None), None, None);
    state.onboarding = None;
    let env = Env {
        system_dark: true,
        scale: 1.0,
    };
    // Tall enough that Settings shows the Orkestia Vault card without scrolling.
    let mut rt = Runtime::new(state, view, (1160.0, 1600.0), env);
    rt.frame(0.0);
    (root, rt)
}

fn tap(rt: &mut Runtime<AppState>, key: &str) {
    rt.frame(0.0);
    let (x, y) = rt
        .find(key)
        .unwrap_or_else(|| panic!("'{key}' not found in the view"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0);
}

fn type_into(rt: &mut Runtime<AppState>, key: &str, text: &str) {
    tap(rt, key);
    rt.key(Key::Text(text.to_owned()).into());
    rt.frame(1.0 / 60.0);
}

/// Empties the form field `key`, then types `text` into it.
fn replace_text(rt: &mut Runtime<AppState>, key: &str, text: &str) {
    let owned = key.to_owned();
    rt.update(move |s, _| {
        let form = &mut s.orkestia.form;
        match owned.as_str() {
            "orkestia-url" => form.url = TextEdit::new(""),
            "orkestia-key" => form.key = TextEdit::new("").secure(),
            "orkestia-org" => form.organization = TextEdit::new(""),
            other => panic!("no field {other}"),
        }
    });
    type_into(rt, key, text);
}

fn keys(rt: &Runtime<AppState>) -> KeyStore {
    rt.state.sync_backend.as_ref().unwrap().keys.clone()
}

#[test]
fn headless_orkestia_vault_full_flow() {
    let server = seeded();
    let (_root, mut rt) = window();

    // Settings → Orkestia Vault → Connect…
    tap(&mut rt, "open-settings-btn");
    assert!(rt.find("settings-orkestia").is_some());
    tap(&mut rt, "settings-orkestia-connect-btn");
    assert!(matches!(rt.state.modal, Some(ModalState::Orkestia)));
    assert_eq!(rt.state.orkestia.form.url.text, client::DEFAULT_URL);

    // A plain-http address elsewhere is refused before anything is sent.
    replace_text(&mut rt, "orkestia-url", "http://vault.example.org/mcp");
    tap(&mut rt, "orkestia-test-btn");
    assert!(
        rt.state
            .orkestia
            .form
            .error
            .as_deref()
            .unwrap()
            .contains("https")
    );
    assert!(server.log().is_empty());

    // A wrong key: refused, and nothing saved.
    replace_text(&mut rt, "orkestia-url", &server.url);
    type_into(&mut rt, "orkestia-key", "ork_wrong");
    tap(&mut rt, "orkestia-test-btn");
    assert_eq!(
        rt.state.orkestia.form.error.as_deref(),
        Some("The Orkestia Vault refused this API key.")
    );
    assert!(keys(&rt).is_empty());

    // The right key: the test reports who it is and what it sees, and saves nothing yet.
    replace_text(&mut rt, "orkestia-key", KEY);
    tap(&mut rt, "orkestia-test-btn");
    let report = rt.state.orkestia.form.report.clone().expect("a report");
    assert_eq!(report.identity.organization, ORG);
    assert_eq!(report.secrets, 2);
    assert!(rt.find("orkestia-report").is_some());
    assert!(keys(&rt).is_empty());
    assert_eq!(rt.state.orkestia.form.organization.text, ORG);

    // Connect: the key goes to the keyring (never config.json) and the vault opens.
    tap(&mut rt, "orkestia-connect-btn");
    assert_eq!(rt.state.vault_kind, VaultKind::Orkestia);
    assert_eq!(rt.state.config.vault, VaultKind::Orkestia);
    let saved = rt.state.config.orkestia.clone().unwrap();
    assert_eq!(saved.organization, ORG);
    assert_eq!(keys(&rt).len(), Some(1));
    assert_eq!(
        keys(&rt).load(&saved.account()).unwrap().unwrap().as_str(),
        KEY
    );
    assert_eq!(
        rt.state.orkestia.form.key.text, "",
        "the typed key is wiped"
    );
    let config_json = serde_json::to_string(&rt.state.config).unwrap();
    assert!(!config_json.contains(KEY));
    assert!(rt.state.modal.is_none());

    // The list and the folders come from the paths.
    rt.frame(1.0);
    assert!(rt.find("entry:team/ops/grafana-admin").is_some());
    assert!(rt.find("entry:aws/prod/deploy").is_some());
    assert!(rt.find("folder:team/ops").is_some());
    assert!(rt.find("orkestia-card").is_some());
    assert!(rt.find("deep-search-btn").is_none());
    let listed_with_reads = server.workflows().iter().any(|w| w == "vault.secret.read");
    assert!(!listed_with_reads, "listing reads no value");

    // Selecting opens the metadata; the value is sealed, as on the real server.
    tap(&mut rt, "entry:team/ops/grafana-admin");
    let opened = rt.state.orkestia.secret.as_deref().expect("opened");
    assert!(opened.sealed);
    assert_eq!(opened.detail.description, "Grafana admin login");
    assert!(rt.state.active_entry.is_none());
    rt.frame(1.0);
    assert!(rt.find("orkestia-sealed").is_some());
    assert!(rt.find("orkestia-version-1").is_some());
    assert!(rt.find("copy-label-username").is_some());

    // A new version over a sealed secret: check-and-set on the version seen, labels kept.
    tap(&mut rt, "orkestia-new-version-btn");
    type_into(&mut rt, "editor-password", "fake-rotated-pw");
    tap(&mut rt, "editor-save-btn");
    let s = server.secret("team/ops/grafana-admin").unwrap();
    assert_eq!(s.versions.len(), 2);
    assert_eq!(
        s.value, "fake-rotated-pw",
        "a one-line value, without pass's newline"
    );
    assert_eq!(s.labels["username"], "admin@example.invalid");
    let write = server
        .log()
        .into_iter()
        .rev()
        .find(|l| l.workflow == "vault.secret.write")
        .unwrap();
    assert_eq!(write.data["cas"], 1);
    assert_eq!(write.data["organization_uuid"], ORG);
    assert_eq!(write.data["mount"], "kv");

    // A new secret: cas 0; a one-line value is stored without pass's newline.
    rt.update(|s, _| s.modal = Some(ModalState::Editor(Box::new(EditorModal::new_entry(None)))));
    rt.frame(1.0 / 60.0);
    type_into(&mut rt, "editor-path", "apps/new-token");
    type_into(&mut rt, "editor-password", "fake-token-123");
    tap(&mut rt, "editor-save-btn");
    assert_eq!(
        server.secret("apps/new-token").unwrap().value,
        "fake-token-123"
    );
    rt.frame(1.0);
    assert!(rt.find("entry:apps/new-token").is_some());

    // Delete asks first, then removes every version.
    tap(&mut rt, "entry:aws/prod/deploy");
    tap(&mut rt, "delete-entry-btn");
    assert!(matches!(
        rt.state.modal,
        Some(ModalState::ConfirmDelete { .. })
    ));
    assert!(server.secret("aws/prod/deploy").is_some());
    tap(&mut rt, "delete-confirm-btn");
    assert!(server.secret("aws/prod/deploy").is_none());
    rt.frame(1.0);
    assert!(rt.find("entry:aws/prod/deploy").is_none());

    // Locking forgets what was opened.
    tap(&mut rt, "entry:team/ops/grafana-admin");
    assert!(rt.state.orkestia.secret.is_some());
    rt.update(|s, tx| s.lock_vault(Some(tx)));
    rt.frame(1.0 / 60.0);
    assert!(rt.state.orkestia.secret.is_none());

    // Back to pass, then into the vault again from Settings, then disconnect.
    tap(&mut rt, "open-settings-btn");
    tap(&mut rt, "settings-orkestia-use-pass-btn");
    assert_eq!(rt.state.vault_kind, VaultKind::Pass);
    assert!(rt.state.entries.is_empty(), "the empty pass store");
    tap(&mut rt, "open-settings-btn");
    tap(&mut rt, "settings-orkestia-open-btn");
    assert_eq!(rt.state.vault_kind, VaultKind::Orkestia);
    assert_eq!(rt.state.entries.len(), 2);
    tap(&mut rt, "open-settings-btn");
    tap(&mut rt, "settings-orkestia-edit-btn");
    tap(&mut rt, "orkestia-disconnect-btn");
    assert_eq!(rt.state.vault_kind, VaultKind::Pass);
    assert!(rt.state.config.orkestia.is_none());
    assert!(keys(&rt).is_empty(), "the key is gone from the keyring");
}

#[test]
fn a_vault_without_its_key_asks_for_it() {
    let server = seeded();
    let (_root, mut rt) = window();
    let c = Connection {
        organization: ORG.into(),
        ..conn(&server)
    };
    rt.update(move |s, _| s.open_orkestia(c));
    rt.frame(1.0);
    assert!(rt.state.orkestia.error.is_some());
    assert!(matches!(rt.state.modal, Some(ModalState::Orkestia)));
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
    replace_text(&mut rt, "orkestia-url", &server.url);
    type_into(&mut rt, "orkestia-key", KEY);
    tap(&mut rt, "onb-orkestia-connect");
    assert!(rt.state.onboarding.is_none());
    assert_eq!(rt.state.vault_kind, VaultKind::Orkestia);
    assert_eq!(rt.state.entries.len(), 2);
}
