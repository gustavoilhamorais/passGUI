//! What the window keeps of the Orkestia Vault, and what its screen does. It's all apart from the
//! pass store's state: switching between the two changes what's on screen, not what the browser
//! extension, the tray or the lock screen work on.

use super::access::{self, Grant, METHODS, ORIGINS, PrincipalKind};
use super::client::{self, MAX_LIST};
use super::workflows::{self, SavedWorkflow};
use super::{
    AccessChange, ApiKey, AuditEvent, Connection, Identity, SecretDetail, SecretSummary,
    SecretValue, SecretWrite, VaultError, VaultReport, VaultRequest, VaultResponse,
};
use crate::app_state::{AppState, ModalState};
use crate::config::VaultKind;
use crate::vault::{
    FolderCount, SortMode, VaultEntryMeta, build_folder_tree, filter_and_sort_entries,
};
use crate::worker::WorkerRequest;
use rune::{TextEdit, Tx};
use serde_json::Value;

/// A value is at most this long.
pub const MAX_VALUE: usize = 256 * 1024;

/// The connection form.
pub struct OrkestiaForm {
    pub url: TextEdit,
    pub organization: TextEdit,
    pub mount: TextEdit,
    pub prefix: TextEdit,
    /// The API key as typed; wiped once it's in the keyring.
    pub key: TextEdit,
    /// The account whose key the keyring already holds: the connected vault's.
    pub saved_account: Option<String>,
    /// Server, organization, mount and folder are shown.
    pub advanced: bool,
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
        let defaults = Connection::default();
        Self {
            url: TextEdit::new(&conn.url),
            organization: TextEdit::new(&conn.organization),
            mount: TextEdit::new(&conn.mount),
            prefix: TextEdit::new(&conn.prefix),
            key: TextEdit::new("").secure(),
            saved_account: None,
            advanced: conn.url != defaults.url
                || conn.mount != defaults.mount
                || !conn.prefix.is_empty(),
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

/// The selected secret's audit events.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Activity {
    #[default]
    Loading,
    Events(Vec<AuditEvent>),
    /// Why they can't be shown.
    Unavailable(String),
}

impl Activity {
    pub fn events(&self) -> &[AuditEvent] {
        match self {
            Self::Events(e) => e,
            _ => &[],
        }
    }
}

/// The organization's saved workflows, read when first needed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Workflows {
    #[default]
    NotLoaded,
    Loading,
    Loaded(Vec<SavedWorkflow>),
    /// Why they can't be listed.
    Unavailable(String),
}

impl Workflows {
    pub fn list(&self) -> &[SavedWorkflow] {
        match self {
            Self::Loaded(list) => list,
            _ => &[],
        }
    }
}

/// A new secret, or a new version of one.
#[derive(Clone, Debug)]
pub struct SecretEditor {
    /// `None`: a new secret. `Some(n)`: a new version over version `n`.
    pub base: Option<u64>,
    pub path: TextEdit,
    /// Secure, and kept exactly as typed.
    pub value: TextEdit,
    /// The typed value is shown.
    pub shown: bool,
    pub description: TextEdit,
    /// One `key: value` per line.
    pub labels: TextEdit,
    /// The description and labels it opened with: what a reload may refresh.
    opened_with: (String, String),
    pub busy: bool,
    pub error: Option<String>,
    /// Why a save didn't happen, when the secret had moved on.
    pub notice: Option<String>,
    pub failures: u32,
}

impl SecretEditor {
    fn new(path: &str, base: Option<u64>, description: &str, labels: &str) -> Self {
        Self {
            base,
            path: TextEdit::new(path),
            value: TextEdit::new("").secure(),
            shown: false,
            description: TextEdit::new(description),
            labels: TextEdit::new(labels),
            opened_with: (description.to_owned(), labels.to_owned()),
            busy: false,
            error: None,
            notice: None,
            failures: 0,
        }
    }

    /// The typed value ends in a way that's easy to paste by accident.
    pub fn stray_whitespace(&self) -> bool {
        let v = &self.value.text;
        !v.is_empty() && v.trim() != v
    }

    fn fail(&mut self, message: impl Into<String>) {
        self.busy = false;
        self.error = Some(message.into());
        self.failures += 1;
    }

    /// The secret moved on: keeps what was typed, over the version that's current now.
    fn rebase(&mut self, latest: &SecretDetail) {
        self.busy = false;
        self.error = None;
        self.base = Some(latest.version);
        let by = latest
            .current()
            .filter(|v| !v.created_by.is_empty())
            .map(|v| format!(" by {}", access::actor_words(&v.created_by)))
            .unwrap_or_default();
        self.notice = Some(format!(
            "Version {} was written{by} while you were editing, so nothing was saved. Save again \
             to write version {} over it.",
            latest.version,
            latest.version + 1
        ));
        let labels = format_labels(&latest.labels);
        if self.description.text == self.opened_with.0 {
            self.description = TextEdit::new(&latest.description);
        }
        if self.labels.text == self.opened_with.1 {
            self.labels = TextEdit::new(&labels);
        }
        self.opened_with = (latest.description.clone(), labels);
        self.failures += 1;
    }
}

/// The "Allow use" form: one new rule, and where the secret may be sent.
#[derive(Clone, Debug)]
pub struct AccessForm {
    pub path: String,
    /// The rules and binding it was opened on.
    pub seen_rules: Vec<Value>,
    pub seen_usage: Option<Value>,
    pub kind: PrincipalKind,
    pub reference: TextEdit,
    /// The picked consumers: workflow types, globs or saved workflows' ORNs.
    pub workflows: Vec<String>,
    pub origins: [bool; ORIGINS.len()],
    pub release: bool,
    pub hosts: TextEdit,
    pub methods: [bool; METHODS.len()],
    pub header: TextEdit,
    pub template: TextEdit,
    /// The binding places the value in a header (else passGUI leaves the placement alone).
    pub header_editable: bool,
    /// What the change does is on screen, waiting for the go.
    pub review: bool,
    pub busy: bool,
    pub error: Option<String>,
    pub failures: u32,
}

impl AccessForm {
    fn new(detail: &SecretDetail) -> Self {
        let mut form = Self {
            path: detail.path.clone(),
            seen_rules: detail.rules.clone(),
            seen_usage: detail.usage.clone(),
            kind: PrincipalKind::Role,
            reference: TextEdit::new(""),
            workflows: Vec::new(),
            origins: ORIGINS.map(|(wire, _)| matches!(wire, "manual" | "schedule")),
            release: false,
            hosts: TextEdit::new(""),
            methods: METHODS.map(|m| m == "GET"),
            header: TextEdit::new(access::DEFAULT_HEADER),
            template: TextEdit::new(access::DEFAULT_TEMPLATE),
            header_editable: true,
            review: false,
            busy: false,
            error: None,
            failures: 0,
        };
        form.fill_binding(detail);
        form
    }

    fn fill_binding(&mut self, detail: &SecretDetail) {
        let Some(binding) = detail.binding() else {
            return;
        };
        self.hosts = TextEdit::new(binding.hosts.join(", "));
        if !binding.methods.is_empty() {
            self.methods = METHODS.map(|m| binding.methods.iter().any(|b| b == m));
        }
        self.header_editable = binding.places_in_header();
        if binding.places_in_header() && !binding.header.is_empty() {
            self.header = TextEdit::new(&binding.header);
            self.template = TextEdit::new(&binding.template);
        }
    }

    /// What the fields ask for.
    pub fn grant(&self) -> Grant {
        let mut hosts: Vec<String> = Vec::new();
        for host in access::split_list(&self.hosts.text) {
            let host = access::host_only(&host);
            if !hosts.contains(&host) {
                hosts.push(host);
            }
        }
        Grant {
            kind: self.kind,
            reference: self.reference.text.trim().to_owned(),
            workflows: self.workflows.clone(),
            origins: ORIGINS
                .iter()
                .zip(self.origins)
                .filter(|(_, on)| *on)
                .map(|((wire, _), _)| (*wire).to_owned())
                .collect(),
            release: self.release,
            hosts,
            methods: METHODS
                .iter()
                .zip(self.methods)
                .filter(|(_, on)| *on)
                .map(|(m, _)| (*m).to_owned())
                .collect(),
            header: self.header_editable.then(|| {
                (
                    self.header.text.trim().to_owned(),
                    self.template.text.trim().to_owned(),
                )
            }),
        }
    }

    /// Picks a workflow, or drops it.
    pub fn toggle_workflow(&mut self, consumer: &str) {
        match self.workflows.iter().position(|w| w == consumer) {
            Some(i) => drop(self.workflows.remove(i)),
            None => self.workflows.push(consumer.to_owned()),
        }
    }

    fn fail(&mut self, message: impl Into<String>) {
        self.busy = false;
        self.error = Some(message.into());
        self.failures += 1;
    }
}

/// A change that only needs a yes.
#[derive(Clone, Debug)]
pub enum Confirm {
    Delete {
        path: String,
        versions: usize,
    },
    RemoveRule {
        path: String,
        rule: Value,
        seen_rules: Vec<Value>,
        seen_usage: Option<Value>,
    },
}

#[derive(Clone, Debug)]
pub struct ConfirmDialog {
    pub what: Confirm,
    pub busy: bool,
    pub error: Option<String>,
}

/// The Orkestia Vault's dialogs ([`ModalState::Orkestia`]).
#[derive(Clone, Debug)]
// `ModalState` boxes it.
#[allow(clippy::large_enum_variant)]
pub enum OrkestiaDialog {
    /// Connect to a vault: the form is [`OrkestiaState::form`].
    Connect,
    Editor(SecretEditor),
    Access(AccessForm),
    Confirm(ConfirmDialog),
}

#[derive(Default)]
pub struct OrkestiaState {
    pub form: OrkestiaForm,
    /// The vault open.
    pub open: Option<OpenVault>,
    /// The vault is being opened.
    pub opening: bool,
    /// The list is being read again.
    pub refreshing: bool,
    /// Why the vault didn't open.
    pub error: Option<String>,
    /// The paths the key sees, and their list-and-tree shape (same order).
    pub secrets: Vec<SecretSummary>,
    entries: Vec<VaultEntryMeta>,
    pub folders: Vec<FolderCount>,
    pub folder: Option<String>,
    pub search: TextEdit,
    pub sort: SortMode,
    pub scroll_start: usize,
    pub selected: Option<String>,
    /// The selected secret's metadata is being read.
    pub loading: bool,
    pub secret: Option<Box<SecretDetail>>,
    pub activity: Activity,
    pub workflows: Workflows,
}

impl OrkestiaState {
    pub fn set_secrets(&mut self, secrets: Vec<SecretSummary>) {
        // A selected secret that left the list was deleted elsewhere.
        if let Some(path) = &self.selected
            && self.secrets.iter().any(|s| s.path == *path)
            && !secrets.iter().any(|s| s.path == *path)
        {
            self.close_secret();
        }
        self.entries = secrets.iter().map(SecretSummary::to_entry).collect();
        self.folders = build_folder_tree(&self.entries);
        self.secrets = secrets;
        if let Some(folder) = &self.folder
            && !self.folders.iter().any(|f| f.path == *folder)
        {
            self.folder = None;
        }
    }

    /// The list stopped at what one listing returns: there may be more.
    pub fn capped(&self) -> bool {
        self.secrets.len() >= MAX_LIST
    }

    /// The rows to show: the folder's, matching the search by path or description.
    pub fn visible(&self) -> Vec<usize> {
        let folder = self.folder.as_deref();
        let query = self.search.text.trim().to_ascii_lowercase();
        let mut out = filter_and_sort_entries(&self.entries, folder, &query, self.sort);
        if !query.is_empty() {
            for i in filter_and_sort_entries(&self.entries, folder, "", self.sort) {
                if !out.contains(&i)
                    && self.secrets[i]
                        .description
                        .to_ascii_lowercase()
                        .contains(&query)
                {
                    out.push(i);
                }
            }
        }
        out
    }

    pub fn close_secret(&mut self) {
        self.selected = None;
        self.loading = false;
        self.secret = None;
        self.activity = Activity::default();
    }

    pub fn close_vault(&mut self) {
        self.close_secret();
        self.open = None;
        self.opening = false;
        self.refreshing = false;
        self.error = None;
        self.workflows = Workflows::default();
        self.set_secrets(Vec::new());
        self.folder = None;
        self.search = TextEdit::new("");
        self.scroll_start = 0;
    }

    /// The list's row for `detail` follows what was just read of it.
    fn refresh_row(&mut self, detail: &SecretDetail) {
        if let Some(row) = self.secrets.iter_mut().find(|s| s.path == detail.path) {
            row.version = detail.version;
            row.description = detail.description.clone();
        }
    }
}

/// `key: value` lines into labels.
pub fn parse_labels(text: &str) -> Result<Vec<(String, String)>, &'static str> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let (k, v) = line
            .split_once([':', '='])
            .map(|(k, v)| (k.trim(), v.trim()))
            .filter(|(k, v)| !k.is_empty() && !v.is_empty())
            .ok_or("Write each label as key: value, one per line.")?;
        if out.iter().any(|(seen, _)| seen == k) {
            return Err("A label's key is used twice.");
        }
        out.push((k.to_owned(), v.to_owned()));
    }
    Ok(out)
}

pub fn format_labels(labels: &[(String, String)]) -> String {
    labels
        .iter()
        .map(|(k, v)| format!("{k}: {v}"))
        .collect::<Vec<_>>()
        .join("\n")
}

impl AppState {
    /// The Orkestia Vault's screen is up (else the pass store's).
    pub fn is_orkestia(&self) -> bool {
        self.vault_kind == VaultKind::Orkestia
    }

    pub fn orkestia_dialog(&self) -> Option<&OrkestiaDialog> {
        match &self.modal {
            Some(ModalState::Orkestia(d)) => Some(d),
            _ => None,
        }
    }

    pub fn orkestia_dialog_mut(&mut self) -> Option<&mut OrkestiaDialog> {
        match &mut self.modal {
            Some(ModalState::Orkestia(d)) => Some(d),
            _ => None,
        }
    }

    fn show_dialog(&mut self, dialog: OrkestiaDialog) {
        self.sidebar_open = false;
        self.modal = Some(ModalState::Orkestia(Box::new(dialog)));
    }

    fn vault_request(&mut self, req: VaultRequest) {
        self.request(WorkerRequest::Vault(req));
    }

    // --- Switching ------------------------------------------------------------------------------

    fn switch_screen(&mut self, kind: VaultKind) {
        self.vault_kind = kind;
        self.config.vault = kind;
        self.save_config();
        self.modal = None;
        self.sidebar_open = false;
        self.password_revealed = false;
        self.show_raw = false;
    }

    /// The vault selector: the Orkestia Vault's screen, opening the vault when it isn't.
    pub fn show_orkestia(&mut self) {
        let Some(conn) = self.config.orkestia.clone() else {
            return self.open_orkestia_dialog();
        };
        if self.orkestia.open.as_ref().is_some_and(|o| o.conn == conn) {
            if !self.is_orkestia() {
                self.switch_screen(VaultKind::Orkestia);
                self.orkestia_refresh();
            }
        } else if !(self.is_orkestia() && self.orkestia.opening) {
            self.open_orkestia(conn);
        }
    }

    /// The vault selector: back to the pass store, as it was left.
    pub fn show_pass(&mut self) {
        if !self.is_orkestia() {
            return;
        }
        self.switch_screen(VaultKind::Pass);
        self.resync_entries();
    }

    /// Opens the Orkestia Vault at `conn`, with its key from the keyring.
    pub fn open_orkestia(&mut self, conn: Connection) {
        self.switch_screen(VaultKind::Orkestia);
        self.orkestia.close_vault();
        self.orkestia.opening = true;
        self.vault_request(VaultRequest::Open(conn));
    }

    /// The sidebar's folder, or all secrets.
    pub fn orkestia_show_folder(&mut self, folder: Option<String>) {
        self.sidebar_open = false;
        self.orkestia.folder = folder;
        self.orkestia.scroll_start = 0;
    }

    /// Keeps the organization's name for the vault selector.
    fn remember_organization(&mut self, identity: &Identity) {
        if self.config.orkestia_name != identity.organization_name {
            self.config.orkestia_name = identity.organization_name.clone();
            self.save_config();
        }
    }

    // --- Connecting -----------------------------------------------------------------------------

    /// Settings → Orkestia Vault: the connection dialog, filled with the saved connection.
    pub fn open_orkestia_dialog(&mut self) {
        self.reset_orkestia_form();
        self.show_dialog(OrkestiaDialog::Connect);
    }

    /// The form, filled with the saved connection (or the defaults).
    pub fn reset_orkestia_form(&mut self) {
        let conn = self.config.orkestia.clone().unwrap_or_default();
        self.orkestia.form = OrkestiaForm::for_connection(&conn);
        self.orkestia.form.saved_account = self
            .config
            .orkestia
            .clone()
            .map(|c| c.normalized().account());
    }

    /// "Test connection".
    pub fn orkestia_test(&mut self) {
        let form = &mut self.orkestia.form;
        if form.busy.is_some() {
            return;
        }
        if let Err(e) = client::check_url(&form.connection().url) {
            form.advanced = true;
            return form.fail(e.to_string());
        }
        form.busy = Some("Testing…");
        form.error = None;
        form.report = None;
        let req = VaultRequest::Test {
            conn: form.connection(),
            key: form.typed_key(),
        };
        self.vault_request(req);
    }

    /// "Connect": tests the connection, saves the key in the keyring and opens the vault.
    pub fn orkestia_connect(&mut self) {
        let form = &mut self.orkestia.form;
        if form.busy.is_some() {
            return;
        }
        if let Err(e) = client::check_url(&form.connection().url) {
            form.advanced = true;
            return form.fail(e.to_string());
        }
        form.busy = Some("Connecting…");
        form.error = None;
        let req = VaultRequest::Connect {
            conn: form.connection(),
            key: form.typed_key(),
        };
        self.vault_request(req);
    }

    /// "Disconnect": deletes the saved key and goes back to the pass store.
    pub fn orkestia_disconnect(&mut self) {
        let Some(conn) = self.config.orkestia.clone() else {
            return;
        };
        self.vault_request(VaultRequest::Forget(conn));
    }

    // --- The list and the secret ------------------------------------------------------------------

    /// Reads the list again, and the secret on screen.
    pub fn orkestia_refresh(&mut self) {
        if self.orkestia.open.is_none() {
            if let Some(conn) = self.config.orkestia.clone() {
                self.open_orkestia(conn);
            }
            return;
        }
        self.orkestia.refreshing = true;
        self.vault_request(VaultRequest::List);
        if self.orkestia.workflows != Workflows::NotLoaded {
            self.orkestia.workflows = Workflows::NotLoaded;
            self.load_workflows();
        }
        if let Some(path) = self.orkestia.selected.clone() {
            self.orkestia_select(path);
        }
    }

    /// Reads the saved workflows, unless they're read or on their way.
    fn load_workflows(&mut self) {
        if matches!(
            self.orkestia.workflows,
            Workflows::NotLoaded | Workflows::Unavailable(_)
        ) {
            self.orkestia.workflows = Workflows::Loading;
            self.vault_request(VaultRequest::Workflows);
        }
    }

    /// Shows a secret: its metadata first, then its activity.
    pub fn orkestia_select(&mut self, path: String) {
        self.touch();
        self.sidebar_open = false;
        if self.orkestia.selected.as_deref() != Some(path.as_str()) {
            self.orkestia.close_secret();
            self.orkestia.selected = Some(path.clone());
        }
        self.orkestia.loading = true;
        self.vault_request(VaultRequest::Load { path: path.clone() });
        self.vault_request(VaultRequest::Activity { path });
    }

    // --- Writing --------------------------------------------------------------------------------

    pub fn orkestia_new_secret(&mut self) {
        let Some(open) = &self.orkestia.open else {
            return;
        };
        let prefix = &open.conn.prefix;
        let folder = self
            .orkestia
            .folder
            .clone()
            .unwrap_or_else(|| prefix.clone());
        let path = if folder.is_empty() {
            String::new()
        } else {
            format!("{folder}/")
        };
        self.show_dialog(OrkestiaDialog::Editor(SecretEditor::new(
            &path, None, "", "",
        )));
    }

    /// A new version of the secret on screen, over the version on screen.
    pub fn orkestia_rotate(&mut self) {
        let Some(secret) = &self.orkestia.secret else {
            return;
        };
        let editor = SecretEditor::new(
            &secret.path,
            Some(secret.version),
            &secret.description,
            &format_labels(&secret.labels),
        );
        self.show_dialog(OrkestiaDialog::Editor(editor));
    }

    pub fn orkestia_save_secret(&mut self) {
        let Some(OrkestiaDialog::Editor(ed)) = self.orkestia_dialog_mut() else {
            return;
        };
        if ed.busy {
            return;
        }
        let Some(path) = client::clean_path(&ed.path.text) else {
            return ed.fail("Write the path like team/ops/api-token.");
        };
        if ed.value.text.is_empty() {
            return ed.fail("Type or generate the value.");
        }
        if ed.value.text.len() > MAX_VALUE {
            return ed.fail("A value is at most 256 KiB.");
        }
        let labels = match parse_labels(&ed.labels.text) {
            Ok(l) => l,
            Err(e) => return ed.fail(e),
        };
        ed.busy = true;
        ed.error = None;
        ed.notice = None;
        // The dialog's path as sent, so its answer is known.
        ed.path = TextEdit::new(&path);
        let write = SecretWrite {
            path,
            value: SecretValue::new(&ed.value.text),
            cas: ed.base.unwrap_or(0),
            description: ed.description.text.trim().to_owned(),
            labels,
        };
        self.vault_request(VaultRequest::Write(write));
    }

    // --- Access ---------------------------------------------------------------------------------

    /// "Allow use": the form for one new rule.
    pub fn orkestia_allow_use(&mut self) {
        let Some(secret) = &self.orkestia.secret else {
            return;
        };
        let form = AccessForm::new(secret);
        self.show_dialog(OrkestiaDialog::Access(form));
        self.load_workflows();
    }

    /// From the form to what it will do.
    pub fn orkestia_review(&mut self) {
        let Some(OrkestiaDialog::Access(form)) = self.orkestia_dialog_mut() else {
            return;
        };
        match form.grant().check(&form.seen_rules) {
            Ok(()) => {
                form.error = None;
                form.review = true;
            }
            Err(e) => form.fail(e),
        }
    }

    /// The reviewed change.
    pub fn orkestia_apply_access(&mut self) {
        let Some(OrkestiaDialog::Access(form)) = self.orkestia_dialog_mut() else {
            return;
        };
        if form.busy || !form.review {
            return;
        }
        let grant = form.grant();
        if let Err(e) = grant.check(&form.seen_rules) {
            return form.fail(e);
        }
        let mut rules = form.seen_rules.clone();
        rules.push(grant.rule(&form.seen_rules));
        let change = AccessChange {
            path: form.path.clone(),
            usage: grant.usage(form.seen_usage.as_ref()),
            seen_rules: form.seen_rules.clone(),
            seen_usage: form.seen_usage.clone(),
            rules: Some(rules),
        };
        form.busy = true;
        form.error = None;
        self.vault_request(VaultRequest::SetAccess(Box::new(change)));
    }

    pub fn orkestia_ask_remove_rule(&mut self, index: usize) {
        let Some(secret) = &self.orkestia.secret else {
            return;
        };
        let Some(rule) = secret.rules.get(index).cloned() else {
            return;
        };
        let dialog = ConfirmDialog {
            what: Confirm::RemoveRule {
                path: secret.path.clone(),
                rule,
                seen_rules: secret.rules.clone(),
                seen_usage: secret.usage.clone(),
            },
            busy: false,
            error: None,
        };
        self.show_dialog(OrkestiaDialog::Confirm(dialog));
    }

    pub fn orkestia_ask_delete(&mut self) {
        let Some(path) = self.orkestia.selected.clone() else {
            return;
        };
        let versions = self
            .orkestia
            .secret
            .as_ref()
            .map_or(0, |s| s.versions.len());
        let dialog = ConfirmDialog {
            what: Confirm::Delete { path, versions },
            busy: false,
            error: None,
        };
        self.show_dialog(OrkestiaDialog::Confirm(dialog));
    }

    pub fn orkestia_confirm(&mut self) {
        let Some(OrkestiaDialog::Confirm(dialog)) = self.orkestia_dialog_mut() else {
            return;
        };
        if dialog.busy {
            return;
        }
        dialog.busy = true;
        dialog.error = None;
        let req = match &dialog.what {
            Confirm::Delete { path, .. } => VaultRequest::Delete { path: path.clone() },
            Confirm::RemoveRule {
                path,
                rule,
                seen_rules,
                seen_usage,
            } => VaultRequest::SetAccess(Box::new(AccessChange {
                path: path.clone(),
                seen_rules: seen_rules.clone(),
                seen_usage: seen_usage.clone(),
                rules: Some(access::without(seen_rules, rule)),
                usage: None,
            })),
        };
        self.vault_request(req);
    }

    // --- Answers --------------------------------------------------------------------------------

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
                self.remember_organization(&report.identity);
                self.onboarding = None;
                self.open_orkestia(report.conn);
                let name = &report.identity.organization_name;
                self.set_toast(
                    format!(
                        "Connected to {}; the API key is in your keyring",
                        if name.is_empty() {
                            "the Orkestia Vault"
                        } else {
                            name
                        }
                    ),
                    false,
                );
            }
            VaultResponse::Connected(Err(e)) => self.orkestia.form.fail(e.to_string()),
            VaultResponse::Opened { conn, result } => {
                self.orkestia.opening = false;
                match result {
                    Ok((identity, secrets)) => {
                        self.orkestia.error = None;
                        self.remember_organization(&identity);
                        self.orkestia.open = Some(OpenVault { conn, identity });
                        self.orkestia.set_secrets(secrets);
                    }
                    Err(e) => {
                        if e == VaultError::NoKey && self.is_orkestia() {
                            self.open_orkestia_dialog();
                        }
                        self.orkestia.error = Some(e.to_string());
                    }
                }
            }
            VaultResponse::Forgotten(result) => match result {
                Ok(()) => {
                    self.show_pass();
                    self.orkestia.close_vault();
                    self.config.orkestia = None;
                    self.config.orkestia_name.clear();
                    self.config.vault = VaultKind::Pass;
                    self.save_config();
                    if matches!(self.orkestia_dialog(), Some(OrkestiaDialog::Connect)) {
                        self.modal = None;
                    }
                    self.set_toast("Disconnected; the API key is gone from your keyring", false);
                }
                Err(e) => self.orkestia.form.fail(e),
            },
            VaultResponse::Workflows(result) => {
                // Another vault's screen doesn't take what was asked of the one before.
                if self.orkestia.workflows == Workflows::Loading {
                    self.orkestia.workflows = match result {
                        Ok(list) => Workflows::Loaded(list),
                        Err(VaultError::AccessDenied | VaultError::Refused(_)) => {
                            Workflows::Unavailable(
                                "This API key can't list your saved workflows.".to_owned(),
                            )
                        }
                        Err(e) => Workflows::Unavailable(format!(
                            "Couldn't list your saved workflows: {e}"
                        )),
                    };
                }
            }
            VaultResponse::Listed(result) => {
                self.orkestia.refreshing = false;
                match result {
                    Ok(secrets) => self.orkestia.set_secrets(secrets),
                    Err(e) => self.set_toast(format!("Couldn't list the vault: {e}"), true),
                }
            }
            VaultResponse::Loaded { path, result } => {
                if self.orkestia.selected.as_deref() != Some(path.as_str()) {
                    return;
                }
                self.orkestia.loading = false;
                match result {
                    Ok(detail) => {
                        // Saved workflows are named by ORN: their names have to be read.
                        let named = detail
                            .parsed_rules()
                            .iter()
                            .flat_map(|r| &r.consumers)
                            .any(|c| workflows::lineage(c).is_some());
                        self.orkestia.refresh_row(&detail);
                        self.orkestia.secret = Some(detail);
                        if named {
                            self.load_workflows();
                        }
                    }
                    Err(e) => {
                        self.orkestia.close_secret();
                        self.set_toast(format!("Couldn't open {path}: {e}"), true);
                    }
                }
            }
            VaultResponse::Activity { path, result } => {
                if self.orkestia.selected.as_deref() != Some(path.as_str()) {
                    return;
                }
                if result.as_ref().is_ok_and(|events| {
                    events
                        .iter()
                        .any(|e| workflows::lineage(&e.workflow_type).is_some())
                }) {
                    self.load_workflows();
                }
                self.orkestia.activity = match result {
                    Ok(events) => Activity::Events(events),
                    Err(VaultError::AccessDenied | VaultError::Refused(_)) => {
                        Activity::Unavailable(
                            "This API key can't read the vault's audit log.".to_owned(),
                        )
                    }
                    Err(e) => Activity::Unavailable(e.to_string()),
                };
            }
            VaultResponse::Written {
                path,
                cas,
                result,
                latest,
            } => self.apply_written(path, cas, result, latest),
            VaultResponse::Deleted { path, result } => match result {
                Ok(()) => {
                    if self.confirming(&path) {
                        self.modal = None;
                    }
                    if self.orkestia.selected.as_deref() == Some(path.as_str()) {
                        self.orkestia.close_secret();
                    }
                    let rest = self
                        .orkestia
                        .secrets
                        .iter()
                        .filter(|s| s.path != path)
                        .cloned()
                        .collect();
                    self.orkestia.set_secrets(rest);
                    self.set_toast(format!("Deleted {path}"), false);
                    self.vault_request(VaultRequest::List);
                }
                Err(e) => self.fail_confirm(&path, format!("Couldn't delete it: {e}")),
            },
            VaultResponse::AccessSet {
                path,
                result,
                latest,
            } => self.apply_access_set(path, result, latest),
        }
        if let Some(tx) = tx {
            tx.animated();
        }
    }

    fn apply_written(
        &mut self,
        path: String,
        cas: u64,
        result: Result<u64, VaultError>,
        latest: Option<Box<SecretDetail>>,
    ) {
        let editing = matches!(
            self.orkestia_dialog(),
            Some(OrkestiaDialog::Editor(e)) if e.busy && e.path.text == path
        );
        match result {
            Ok(version) => {
                if editing {
                    self.modal = None;
                }
                self.set_toast(
                    if cas == 0 {
                        format!("Created {path}")
                    } else {
                        format!("Saved version {version} of {path}")
                    },
                    false,
                );
                self.vault_request(VaultRequest::List);
                self.orkestia_select(path);
            }
            Err(e) => {
                if let Some(latest) = &latest
                    && self.orkestia.selected.as_deref() == Some(path.as_str())
                {
                    self.orkestia.refresh_row(latest);
                    self.orkestia.secret = Some(latest.clone());
                }
                let message = match (&e, cas) {
                    (VaultError::Conflict, 0) => "A secret already exists at that path.".to_owned(),
                    _ => e.to_string(),
                };
                match self.orkestia_dialog_mut() {
                    Some(OrkestiaDialog::Editor(ed)) if editing => match latest {
                        Some(latest) if cas > 0 => ed.rebase(&latest),
                        _ => ed.fail(message),
                    },
                    _ => self.set_toast(format!("Couldn't save {path}: {message}"), true),
                }
            }
        }
    }

    fn apply_access_set(
        &mut self,
        path: String,
        result: Result<(), VaultError>,
        latest: Option<Box<SecretDetail>>,
    ) {
        if let Some(latest) = &latest
            && self.orkestia.selected.as_deref() == Some(path.as_str())
        {
            self.orkestia.refresh_row(latest);
            self.orkestia.secret = Some(latest.clone());
            self.orkestia.activity = Activity::Loading;
            self.vault_request(VaultRequest::Activity { path: path.clone() });
        }
        match result {
            Ok(()) => {
                let ours = match self.orkestia_dialog() {
                    Some(OrkestiaDialog::Access(f)) => f.path == path,
                    _ => self.confirming(&path),
                };
                if ours {
                    self.modal = None;
                }
                self.set_toast(format!("Access to {path} updated"), false);
            }
            Err(e) => {
                let message = e.to_string();
                match self.orkestia_dialog_mut() {
                    Some(OrkestiaDialog::Access(form)) if form.path == path => {
                        if let Some(latest) = latest {
                            // What the next review compares with; an untouched binding follows.
                            let untouched = binding_fields(form)
                                == binding_fields(&AccessForm::new(&SecretDetail {
                                    usage: form.seen_usage.clone(),
                                    ..Default::default()
                                }));
                            form.seen_rules = latest.rules.clone();
                            form.seen_usage = latest.usage.clone();
                            if untouched {
                                form.fill_binding(&latest);
                            }
                        }
                        form.review = false;
                        form.fail(message);
                    }
                    _ => self.fail_confirm(&path, message),
                }
            }
        }
    }

    /// A confirmation about `path` is up.
    fn confirming(&self, path: &str) -> bool {
        matches!(
            self.orkestia_dialog(),
            Some(OrkestiaDialog::Confirm(ConfirmDialog {
                what: Confirm::Delete { path: p, .. } | Confirm::RemoveRule { path: p, .. },
                ..
            })) if p == path
        )
    }

    fn fail_confirm(&mut self, path: &str, message: String) {
        if !self.confirming(path) {
            return self.set_toast(message, true);
        }
        if let Some(OrkestiaDialog::Confirm(dialog)) = self.orkestia_dialog_mut() {
            dialog.busy = false;
            dialog.error = Some(message);
        }
    }
}

fn binding_fields(f: &AccessForm) -> (String, [bool; METHODS.len()], String, String) {
    (
        f.hosts.text.clone(),
        f.methods,
        f.header.text.clone(),
        f.template.text.clone(),
    )
}

/// Made-up Orkestia Vault data for `--snap` scenes and UI tests: no real organization, path or
/// value.
pub mod demo {
    use super::*;
    use crate::orkestia::client::VersionInfo;
    use serde_json::json;

    pub const ORG: &str = "0f1e2d3c4b5a69788796a5b4c3d2e1f0";
    const ME: &str = "3e8a61f2c4d07b954e1a2b3c4d5e6f70";
    const AGENT: &str = "0b9f2d11a7c34e5f9012ab34cd56ef78";
    const RELEASE_NOTES: &str = "orn:orkestia:composition:0f1e2d3c4b5a69788796a5b4c3d2e1f0:lineage/5d1c7a0e9b8f4e2a8c6b1f3a9d7e5c42";

    /// The organization's saved workflows, one with more to say than fits on a line.
    pub fn workflows() -> Vec<SavedWorkflow> {
        let saved = |orn: &str, name: &str, about: &str| SavedWorkflow {
            orn: orn.to_owned(),
            name: name.to_owned(),
            about: about.to_owned(),
            step_types: vec!["vault.http.request".to_owned()],
        };
        vec![
            saved(
                "orn:orkestia:composition:0f1e2d3c4b5a69788796a5b4c3d2e1f0:lineage/9a3f2c8d1e7b4a6c8d5e0f1a2b3c4d5e",
                "Nightly invoices: charge every open invoice and tell finance what failed",
                "Charges the day's open invoices through the payments API, every night at 2:00. A \
                 failed charge is retried once, then a summary of what failed goes to the finance \
                 channel.",
            ),
            saved(
                RELEASE_NOTES,
                "Publish release notes",
                "Posts the release notes to GitHub when a tag is pushed.",
            ),
        ]
    }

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
                updated_unix: client::parse_timestamp(updated).unwrap_or(0),
            })
            .collect()
    }

    /// The release bot's token: one rule, a binding and a history.
    pub fn release_bot() -> SecretDetail {
        let v = |version: u64, state: &str, at: &str, by: String| VersionInfo {
            version,
            state: state.to_owned(),
            created_at: at.to_owned(),
            created_by: by,
        };
        SecretDetail {
            path: "github/release-bot".to_owned(),
            version: 5,
            max_versions: 10,
            description: "Release automation token".to_owned(),
            labels: vec![("owner".into(), "platform-team".into())],
            versions: vec![
                v(
                    3,
                    "destroyed",
                    "2026-09-02T10:00:00+00:00",
                    format!("member:{ME}"),
                ),
                v(
                    4,
                    "active",
                    "2026-11-20T09:30:00+00:00",
                    format!("agent:{AGENT}"),
                ),
                v(
                    5,
                    "active",
                    "2026-12-18T09:12:00+00:00",
                    format!("member:{ME}"),
                ),
            ],
            created_by: format!("member:{ME}"),
            updated_by: format!("member:{ME}"),
            rules: vec![json!({
                "name": "role-admin",
                "principals": [{ "kind": "role", "ref": "admin" }],
                "consumers": ["vault.http.request", RELEASE_NOTES, "github.*"],
                "modes": ["broker"],
                "origins": ["manual", "schedule"],
                "destinations": [],
                "limits": {}
            })],
            usage: Some(json!({
                "allowed_hosts": ["api.github.com"],
                "methods": ["GET", "POST"],
                "placement": { "kind": "header", "name": "Authorization", "template": "Bearer {value}" }
            })),
        }
    }

    pub fn activity() -> Vec<AuditEvent> {
        let e = |at: &str, operation: &str, outcome: &str, kind: &str, id: &str, reason: &str| {
            AuditEvent {
                at: at.to_owned(),
                operation: operation.to_owned(),
                outcome: outcome.to_owned(),
                principal_kind: kind.to_owned(),
                principal_ref: id.to_owned(),
                reason: reason.to_owned(),
                workflow_type: String::new(),
                version: None,
            }
        };
        vec![
            e(
                "2026-12-19T02:00:11+00:00",
                "secret.use",
                "allowed",
                "member",
                ME,
                "rule role-admin",
            ),
            e(
                "2026-12-18T22:41:03+00:00",
                "secret.use",
                "denied",
                "agent",
                AGENT,
                "rule: principal_not_allowed",
            ),
            e(
                "2026-12-18T09:12:00+00:00",
                "secret.write",
                "allowed",
                "member",
                ME,
                "admin",
            ),
        ]
    }

    /// The window on the demo vault (dark theme), `github/release-bot` selected.
    pub fn open_vault(s: &mut AppState) {
        let conn = connection();
        s.config.orkestia = Some(conn.clone());
        s.config.orkestia_name = identity().organization_name;
        s.config.vault = VaultKind::Orkestia;
        s.vault_kind = VaultKind::Orkestia;
        s.orkestia.close_vault();
        s.orkestia.open = Some(OpenVault {
            conn,
            identity: identity(),
        });
        s.orkestia.workflows = Workflows::Loaded(workflows());
        s.orkestia.set_secrets(summaries());
        s.orkestia.selected = Some("github/release-bot".to_owned());
        s.orkestia.secret = Some(Box::new(release_bot()));
        s.orkestia.activity = Activity::Events(activity());
    }

    /// The same, on a secret no rule lets anyone use.
    pub fn open_unused(s: &mut AppState) {
        open_vault(s);
        let mut detail = release_bot();
        detail.path = "payments/stripe-live".to_owned();
        detail.version = 2;
        detail.description = "Stripe live key".to_owned();
        detail.labels = vec![("owner".into(), "billing".into())];
        detail.versions.remove(0);
        for (v, (number, at)) in detail.versions.iter_mut().zip([
            (1, "2026-09-02T10:00:00+00:00"),
            (2, "2026-11-28T18:30:00+00:00"),
        ]) {
            v.version = number;
            v.created_at = at.to_owned();
            v.created_by = format!("member:{ME}");
        }
        detail.rules.clear();
        detail.usage = None;
        s.orkestia.selected = Some(detail.path.clone());
        s.orkestia.secret = Some(Box::new(detail));
        s.orkestia.activity = Activity::Events(Vec::new());
    }

    /// The "Allow use" form over that secret, filled in.
    pub fn allow_use(s: &mut AppState, review: bool) {
        open_unused(s);
        s.orkestia_allow_use();
        if let Some(OrkestiaDialog::Access(form)) = s.orkestia_dialog_mut() {
            form.reference = TextEdit::new("admin");
            form.workflows = vec!["vault.http.request".to_owned(), workflows()[0].orn.clone()];
            form.hosts = TextEdit::new("api.stripe.com");
            form.review = review;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_key_value_lines() {
        assert_eq!(
            parse_labels("owner: ops\n\n url = https://a.example.org \n").unwrap(),
            [
                ("owner".to_owned(), "ops".to_owned()),
                ("url".to_owned(), "https://a.example.org".to_owned())
            ]
        );
        assert!(parse_labels("owner").is_err());
        assert!(parse_labels("a: 1\na: 2").is_err());
        let labels = vec![("owner".to_owned(), "ops".to_owned())];
        assert_eq!(parse_labels(&format_labels(&labels)).unwrap(), labels);
    }

    #[test]
    fn the_search_reads_descriptions_too() {
        let mut state = OrkestiaState::default();
        state.set_secrets(demo::summaries());
        state.search = TextEdit::new("webhook");
        let found: Vec<_> = state
            .visible()
            .into_iter()
            .map(|i| state.secrets[i].path.as_str())
            .collect();
        assert_eq!(found, ["team/ops/pagerduty"]);
        state.folder = Some("payments".into());
        assert!(state.visible().is_empty());
    }
}
