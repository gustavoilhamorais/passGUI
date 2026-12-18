//! What the window keeps of the Orkestia Vault, and what its buttons do: the connection form
//! (Settings and the onboarding share it), the vault while it's open, and the secret opened.

use super::{
    ApiKey, Connection, Identity, OpenedSecret, VaultError, VaultReport, VaultRequest,
    VaultResponse,
};
use crate::app_state::{AppState, ModalState};
use crate::config::VaultKind;
use crate::worker::WorkerRequest;
use rune::{TextEdit, Tx};

/// The connection form.
pub struct OrkestiaForm {
    pub url: TextEdit,
    pub organization: TextEdit,
    pub mount: TextEdit,
    pub prefix: TextEdit,
    /// The API key as typed; wiped once it's in the keyring.
    pub key: TextEdit,
    /// Work in flight, said on the busy button.
    pub busy: Option<&'static str>,
    pub error: Option<String>,
    /// Errors so far: each one replays the error's shake.
    pub failures: u32,
    /// The last successful test.
    pub report: Option<VaultReport>,
}

impl Default for OrkestiaForm {
    fn default() -> Self {
        Self::for_connection(&Connection::default())
    }
}

impl OrkestiaForm {
    pub fn for_connection(conn: &Connection) -> Self {
        Self {
            url: TextEdit::new(&conn.url),
            organization: TextEdit::new(&conn.organization),
            mount: TextEdit::new(&conn.mount),
            prefix: TextEdit::new(&conn.prefix),
            key: TextEdit::new("").secure(),
            busy: None,
            error: None,
            failures: 0,
            report: None,
        }
    }

    pub fn connection(&self) -> Connection {
        Connection {
            url: self.url.text.clone(),
            organization: self.organization.text.clone(),
            mount: self.mount.text.clone(),
            prefix: self.prefix.text.clone(),
        }
        .normalized()
    }

    fn typed_key(&self) -> Option<ApiKey> {
        let key = ApiKey::new(&self.key.text);
        (!key.is_empty()).then_some(key)
    }

    fn fail(&mut self, message: impl Into<String>) {
        self.busy = None;
        self.report = None;
        self.error = Some(message.into());
        self.failures += 1;
    }

    fn clear_key(&mut self) {
        self.key = TextEdit::new("").secure();
    }
}

/// The Orkestia Vault open in the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenVault {
    pub conn: Connection,
    pub identity: Identity,
}

#[derive(Default)]
pub struct OrkestiaState {
    pub form: OrkestiaForm,
    /// The vault open (while [`AppState::vault_kind`] is [`VaultKind::Orkestia`]).
    pub open: Option<OpenVault>,
    /// The vault is being opened.
    pub opening: bool,
    /// Why the vault didn't open.
    pub error: Option<String>,
    /// The secret selected, as opened: metadata, and its value where the vault released it
    /// (moved into [`AppState::active_entry`]).
    pub secret: Option<Box<OpenedSecret>>,
    /// The vault released a value to this key (else it keeps them sealed, or none was opened).
    pub releases_values: bool,
}

impl OrkestiaState {
    pub fn close_secret(&mut self) {
        self.secret = None;
    }

    pub fn close_vault(&mut self) {
        self.open = None;
        self.opening = false;
        self.error = None;
        self.secret = None;
        self.releases_values = false;
    }
}

impl AppState {
    pub fn is_orkestia(&self) -> bool {
        self.vault_kind == VaultKind::Orkestia
    }

    /// Settings → Orkestia Vault: the connection dialog, filled with the saved connection.
    pub fn open_orkestia_dialog(&mut self) {
        self.reset_orkestia_form();
        self.modal = Some(ModalState::Orkestia);
    }

    /// The form, filled with the saved connection (or the defaults).
    pub fn reset_orkestia_form(&mut self) {
        let conn = self.config.orkestia.clone().unwrap_or_default();
        self.orkestia.form = OrkestiaForm::for_connection(&conn);
    }

    /// "Test connection".
    pub fn orkestia_test(&mut self) {
        let form = &mut self.orkestia.form;
        if form.busy.is_some() {
            return;
        }
        if let Err(e) = super::client::check_url(&form.connection().url) {
            return form.fail(e.to_string());
        }
        form.busy = Some("Testing…");
        form.error = None;
        form.report = None;
        let req = VaultRequest::Test {
            conn: form.connection(),
            key: form.typed_key(),
        };
        self.request(WorkerRequest::Vault(req));
    }

    /// "Connect": tests the connection, saves the key in the keyring and opens the vault.
    pub fn orkestia_connect(&mut self) {
        let form = &mut self.orkestia.form;
        if form.busy.is_some() {
            return;
        }
        if let Err(e) = super::client::check_url(&form.connection().url) {
            return form.fail(e.to_string());
        }
        form.busy = Some("Connecting…");
        form.error = None;
        let req = VaultRequest::Connect {
            conn: form.connection(),
            key: form.typed_key(),
        };
        self.request(WorkerRequest::Vault(req));
    }

    /// "Disconnect": deletes the saved key and goes back to the pass store.
    pub fn orkestia_disconnect(&mut self) {
        let Some(conn) = self.config.orkestia.clone() else {
            return;
        };
        self.request(WorkerRequest::Vault(VaultRequest::Forget(conn)));
    }

    /// Opens the Orkestia Vault at `conn`: forgets everything of the vault open now.
    pub fn open_orkestia(&mut self, conn: Connection) {
        self.vault_kind = VaultKind::Orkestia;
        self.store_dir = None;
        self.store_dir_display = format!("Orkestia Vault · {}", conn.describe());
        self.forget_open_vault();
        self.orkestia.close_vault();
        self.orkestia.opening = true;
        self.request(WorkerRequest::Vault(VaultRequest::Use(conn)));
    }

    /// Back to the pass store from the Orkestia Vault.
    pub fn use_pass_store(&mut self) {
        self.vault_kind = VaultKind::Pass;
        self.config.vault = VaultKind::Pass;
        self.save_config();
        self.orkestia.close_vault();
        self.store_dir = self.pass_dir.clone();
        self.store_dir_display = self
            .pass_dir
            .as_ref()
            .map(|d| d.display().to_string())
            .unwrap_or_default();
        self.forget_open_vault();
        self.lock_on_check = true;
        self.request(WorkerRequest::UsePass);
        self.request(WorkerRequest::CheckUnlock);
    }

    /// Clears the list, the selection and anything opened.
    fn forget_open_vault(&mut self) {
        self.entries.clear();
        self.folders.clear();
        self.filtered_indices.clear();
        self.selected_folder = None;
        self.selected_path = None;
        self.active_entry = None;
        self.decrypting = false;
        self.password_revealed = false;
        self.show_raw = false;
        self.deep_search_active = false;
        self.deep_search_results.clear();
        self.git_status = Default::default();
        self.unlock = Default::default();
        self.lock = None;
        self.modal = None;
    }

    pub(crate) fn apply_vault(&mut self, resp: VaultResponse, tx: Option<&mut Tx>) {
        match resp {
            VaultResponse::Tested(result) => {
                let form = &mut self.orkestia.form;
                form.busy = None;
                match result {
                    Ok(report) => {
                        form.error = None;
                        form.organization = TextEdit::new(&report.conn.organization);
                        form.report = Some(report);
                    }
                    Err(e) => form.fail(e.to_string()),
                }
            }
            VaultResponse::Connected(Ok(report)) => {
                let form = &mut self.orkestia.form;
                form.busy = None;
                form.error = None;
                form.clear_key();
                form.organization = TextEdit::new(&report.conn.organization);
                form.report = Some(report.clone());
                self.config.orkestia = Some(report.conn.clone());
                self.config.vault = VaultKind::Orkestia;
                self.save_config();
                self.onboarding = None;
                self.open_orkestia(report.conn);
                self.set_toast(
                    format!(
                        "Connected to {}; the API key is in your keyring",
                        if report.identity.organization_name.is_empty() {
                            "the Orkestia Vault"
                        } else {
                            &report.identity.organization_name
                        }
                    ),
                    false,
                );
            }
            VaultResponse::Connected(Err(e)) => self.orkestia.form.fail(e.to_string()),
            VaultResponse::Opened { conn, result } => {
                if !self.is_orkestia() {
                    return;
                }
                self.orkestia.opening = false;
                match result {
                    Ok((identity, entries)) => {
                        self.orkestia.error = None;
                        self.orkestia.open = Some(OpenVault { conn, identity });
                        self.set_entries(entries);
                    }
                    Err(e) => {
                        if e == VaultError::NoKey {
                            self.reset_orkestia_form();
                            self.modal = Some(ModalState::Orkestia);
                        }
                        self.orkestia.error = Some(e.to_string());
                    }
                }
            }
            VaultResponse::Entry { path, result } => {
                if !self.is_orkestia() || self.selected_path.as_deref() != Some(path.as_str()) {
                    return;
                }
                self.decrypting = false;
                match result {
                    Ok(mut opened) => {
                        self.active_entry = opened.value.take().map(|v| *v);
                        self.orkestia.releases_values = self.active_entry.is_some();
                        self.password_revealed = false;
                        self.show_raw = false;
                        self.orkestia.secret = Some(opened);
                    }
                    Err(e) => {
                        self.active_entry = None;
                        self.orkestia.secret = None;
                        self.set_toast(format!("Couldn't open {path}: {e}"), true);
                    }
                }
            }
            VaultResponse::Forgotten(result) => match result {
                Ok(()) => {
                    self.config.orkestia = None;
                    self.config.vault = VaultKind::Pass;
                    self.save_config();
                    if matches!(self.modal, Some(ModalState::Orkestia)) {
                        self.modal = None;
                    }
                    if self.is_orkestia() {
                        self.use_pass_store();
                    }
                    self.set_toast("Disconnected; the API key is gone from your keyring", false);
                }
                Err(e) => self.orkestia.form.fail(e),
            },
        }
        if let Some(tx) = tx {
            tx.animated();
        }
    }
}

/// Made-up Orkestia Vault data for `--snap` scenes and UI tests: no real organization, path or
/// value.
pub mod demo {
    use super::*;
    use crate::orkestia::client::{SecretDetail, VersionInfo};
    use crate::orkestia::{OpenedSecret, SecretSummary};

    pub const ORG: &str = "0f1e2d3c4b5a69788796a5b4c3d2e1f0";

    pub fn connection() -> Connection {
        Connection {
            organization: ORG.to_owned(),
            ..Connection::default()
        }
    }

    pub fn identity() -> Identity {
        Identity {
            organization: ORG.to_owned(),
            organization_name: "Acme Robotics".to_owned(),
            user: "ops-bot@acme.example".to_owned(),
            server: "orkestia-mcp 4.2".to_owned(),
        }
    }

    pub fn report() -> VaultReport {
        VaultReport {
            identity: identity(),
            conn: connection(),
            secrets: 7,
            key_saved: false,
        }
    }

    /// `(path, version, description, updated)`.
    const SECRETS: &[(&str, u64, &str, &str)] = &[
        (
            "aws/prod/deploy",
            3,
            "CI deploy role",
            "2026-12-17T21:04:00+00:00",
        ),
        (
            "aws/staging/deploy",
            1,
            "Staging deploy role",
            "2026-12-02T13:40:00+00:00",
        ),
        (
            "github/release-bot",
            5,
            "Release automation token",
            "2026-12-18T09:12:00+00:00",
        ),
        (
            "payments/stripe-live",
            2,
            "Stripe live key",
            "2026-11-28T18:30:00+00:00",
        ),
        (
            "payments/stripe-test",
            4,
            "Stripe test key",
            "2026-12-10T11:05:00+00:00",
        ),
        (
            "team/ops/grafana-admin",
            6,
            "Grafana admin login",
            "2026-12-16T15:22:00+00:00",
        ),
        (
            "team/ops/pagerduty",
            1,
            "On-call webhook",
            "2026-10-30T08:00:00+00:00",
        ),
    ];

    pub fn summaries() -> Vec<SecretSummary> {
        SECRETS
            .iter()
            .map(|(path, version, description, updated)| SecretSummary {
                path: (*path).to_owned(),
                version: *version,
                description: (*description).to_owned(),
                updated_unix: crate::orkestia::client::parse_timestamp(updated).unwrap_or(0),
            })
            .collect()
    }

    /// The Grafana login, sealed, with its history.
    pub fn grafana() -> OpenedSecret {
        let v = |version: u64, state: &str, at: &str, by: &str| VersionInfo {
            version,
            state: state.to_owned(),
            created_at: at.to_owned(),
            created_by: by.to_owned(),
        };
        OpenedSecret {
            path: "team/ops/grafana-admin".to_owned(),
            detail: SecretDetail {
                path: "team/ops/grafana-admin".to_owned(),
                version: 6,
                max_versions: 10,
                description: "Grafana admin login".to_owned(),
                labels: vec![
                    ("owner".into(), "platform-team".into()),
                    ("url".into(), "https://grafana.acme.example".into()),
                    ("username".into(), "admin@acme.example".into()),
                ],
                versions: vec![
                    v(
                        3,
                        "destroyed",
                        "2026-09-02T10:00:00+00:00",
                        "member:5a1c7e90",
                    ),
                    v(4, "deleted", "2026-10-14T16:45:00+00:00", "member:5a1c7e90"),
                    v(5, "active", "2026-11-20T09:30:00+00:00", "agent:0b9f2d11"),
                    v(6, "active", "2026-12-16T15:22:00+00:00", "member:3e8a61f2"),
                ],
                created_by: "member:5a1c7e90".to_owned(),
                updated_by: "member:3e8a61f2".to_owned(),
                rules: 2,
                allowed_hosts: vec!["grafana.acme.example".to_owned()],
            },
            value: None,
            sealed: true,
        }
    }

    /// The window with the demo vault open (dark theme), `team/ops/grafana-admin` selected.
    pub fn open_vault(s: &mut AppState) {
        let conn = connection();
        s.config.orkestia = Some(conn.clone());
        s.config.vault = VaultKind::Orkestia;
        s.vault_kind = VaultKind::Orkestia;
        s.store_dir = None;
        s.store_dir_display = format!("Orkestia Vault · {}", conn.describe());
        s.git_status = Default::default();
        s.orkestia.open = Some(OpenVault {
            conn,
            identity: identity(),
        });
        s.orkestia.opening = false;
        s.selected_folder = None;
        s.set_entries(summaries().iter().map(SecretSummary::to_entry).collect());
        s.selected_path = Some("team/ops/grafana-admin".to_owned());
        s.active_entry = None;
        s.orkestia.secret = Some(Box::new(grafana()));
    }
}
