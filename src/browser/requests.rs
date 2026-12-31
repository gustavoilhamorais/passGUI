//! What passGUI does with a request from the browser extension, on the UI thread: check it,
//! find the entries it concerns from the site index (no decryption), and either answer at once,
//! put up the passkey prompt, or hand the decryption to the vault worker
//! ([`super::work`]), which answers once it's done.

use super::protocol::{CreationOptions, Envelope, Outbox, Reply, Request, RequestOptions, code};
use crate::app_state::AppState;
use crate::passkey::webauthn::Verification;
use crate::passkey::{Algorithm, origin, unb64};
use crate::site_index::{PASSKEY_FOLDER, PasskeyCandidate, unique_passkey_path, url_host};
use crate::worker::WorkerRequest;
use serde_json::json;
use std::time::{Duration, Instant};

/// How long a passkey prompt waits for an answer when the site sets no `timeout`.
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(300);
const MIN_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_TIMEOUT: Duration = Duration::from_secs(600);

/// A passkey request waiting for the user in passGUI's prompt.
#[derive(Debug)]
pub struct PasskeyPrompt {
    pub reply: Reply,
    /// The page's origin, as the browser reported it.
    pub origin: String,
    pub rp_id: String,
    pub client_data_hash: [u8; 32],
    pub kind: PromptKind,
    pub deadline: Instant,
}

#[derive(Debug)]
pub enum PromptKind {
    /// Sign in with one of these passkeys.
    SignIn {
        accounts: Vec<PasskeyCandidate>,
        selected: usize,
        /// The site's `allowCredentials`, base64url; empty for any of its passkeys.
        allow: Vec<String>,
    },
    /// Make a passkey and store it in one of `targets`.
    Create(Box<NewPasskey>),
    /// The site is registering an account passGUI already holds a passkey for (its
    /// `excludeCredentials`). Approving tells the site so, which it learns only with consent.
    Excluded { path: String },
}

#[derive(Debug)]
pub struct NewPasskey {
    pub rp_name: Option<String>,
    pub user_handle: Vec<u8>,
    pub user_name: Option<String>,
    pub user_display_name: Option<String>,
    pub algorithms: Vec<i64>,
    pub targets: Vec<CreateTarget>,
    pub selected: usize,
}

/// Where a new passkey is stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CreateTarget {
    /// A new entry under `passkeys/<rpId>/`.
    NewEntry(String),
    /// An existing login for the site, which gains the passkey's lines.
    Attach(String),
}

impl CreateTarget {
    pub fn path(&self) -> &str {
        match self {
            Self::NewEntry(p) | Self::Attach(p) => p,
        }
    }
}

impl PasskeyPrompt {
    fn demo(kind: PromptKind) -> Self {
        let (tx, _) = std::sync::mpsc::channel();
        Self {
            reply: Reply::new(1, Outbox { conn: 0, tx }),
            origin: "https://cloud.example.org".into(),
            rp_id: "cloud.example.org".into(),
            client_data_hash: [0; 32],
            kind,
            deadline: Instant::now() + DEFAULT_TIMEOUT,
        }
    }

    /// A sign-in prompt with made-up accounts, for `--snap` scenes and UI tests; its answer goes
    /// nowhere.
    pub fn demo_sign_in() -> Self {
        Self::demo(PromptKind::SignIn {
            accounts: vec![
                PasskeyCandidate {
                    path: "work/acme-cloud".into(),
                    user_name: "demo@example.org".into(),
                    credential_id: Some("AAAA".into()),
                },
                PasskeyCandidate {
                    path: "passkeys/cloud.example.org/ops".into(),
                    user_name: "ops@example.org".into(),
                    credential_id: Some("AAAB".into()),
                },
            ],
            selected: 0,
            allow: Vec::new(),
        })
    }

    /// A save-a-passkey prompt, as [`Self::demo_sign_in`].
    pub fn demo_create() -> Self {
        Self::demo(PromptKind::Create(Box::new(NewPasskey {
            rp_name: Some("Acme Cloud".into()),
            user_handle: b"demo".to_vec(),
            user_name: Some("demo@example.org".into()),
            user_display_name: Some("Demo User".into()),
            algorithms: vec![-7],
            targets: vec![
                CreateTarget::Attach("work/acme-cloud".into()),
                CreateTarget::NewEntry("passkeys/cloud.example.org/demo@example.org".into()),
            ],
            selected: 0,
        })))
    }

    /// The account the prompt is about, for its title.
    pub fn account(&self) -> Option<&str> {
        match &self.kind {
            PromptKind::SignIn {
                accounts, selected, ..
            } => accounts.get(*selected).map(|a| a.user_name.as_str()),
            PromptKind::Create(np) => np.user_name.as_deref().or(np.user_display_name.as_deref()),
            PromptKind::Excluded { path } => path.rsplit('/').next(),
        }
    }
}

impl AppState {
    /// Answers or starts work on one request from the browser extension.
    pub fn handle_browser_request(&mut self, envelope: Envelope, out: Outbox) {
        self.handle_browser_request_with_tx(envelope, out, None);
    }

    /// Like [`Self::handle_browser_request`], with access to the event-loop `Tx` (used by
    /// `update_test` in test builds so `install` / `quit` can call `tx.quit()`).
    pub fn handle_browser_request_with_tx(
        &mut self,
        envelope: Envelope,
        out: Outbox,
        tx: Option<&mut rune::Tx>,
    ) {
        let _ = &tx;
        let reply = Reply::new(envelope.id, out);
        match envelope.request {
            Request::Hello { version, browser } => {
                self.record_extension_hello(version.as_deref(), browser.as_deref());
                let status = self.browser_status();
                reply.ok(status);
            }
            Request::Status => {
                let status = self.browser_status();
                reply.ok(status);
            }
            Request::Show => {
                self.wants_window = true;
                reply.ok(json!({}));
            }
            Request::Cancel { target } => {
                if self
                    .passkey_prompt
                    .as_ref()
                    .is_some_and(|p| p.reply.id() == target && p.reply.conn() == reply.conn())
                {
                    // Dropping the prompt answers the cancelled request.
                    self.passkey_prompt = None;
                }
                reply.ok(json!({}));
            }
            #[cfg(feature = "update-test")]
            Request::UpdateTest { action } => {
                self.handle_update_test_ipc(&action, reply, tx);
            }
            _ if self.update.is_locked_for_install() => reply.err(
                code::BUSY,
                "passGUI is locking the vault to install an update.",
            ),
            _ if !self.has_vault() => reply.err(code::NO_VAULT, "passGUI has no vault set up yet."),
            request => {
                self.resync_entries();
                self.handle_vault_request(request, reply);
            }
        }
    }

    #[cfg(feature = "update-test")]
    fn handle_update_test_ipc(
        &mut self,
        action: &str,
        reply: Reply,
        tx: Option<&mut rune::Tx>,
    ) {
        match action {
            "check" => {
                self.check_for_updates();
                reply.ok(self.update_test_state_json());
            }
            "download" => {
                self.download_appimage_update();
                reply.ok(self.update_test_state_json());
            }
            "install" => {
                self.install_appimage_update(tx);
                reply.ok(self.update_test_state_json());
            }
            "cancel" => {
                self.cancel_update_before_lock();
                reply.ok(self.update_test_state_json());
            }
            "quit" => {
                let state = self.update_test_state_json();
                reply.ok(state);
                if let Some(tx) = tx {
                    tx.quit();
                }
            }
            "state" => {
                reply.ok(self.update_test_state_json());
            }
            other => reply.err(code::BAD_REQUEST, format!("unknown update_test action: {other}")),
        }
    }

    #[cfg(feature = "update-test")]
    fn update_test_state_json(&self) -> serde_json::Value {
        use crate::update::worker::UpdateStatus;
        let (state_name, available_version, downloaded, total, reason, staged_path) =
            match &self.update.status {
                UpdateStatus::Unavailable(r) => ("unavailable", None, None, None, Some(r.to_string()), None),
                UpdateStatus::Idle => ("idle", None, None, None, None, None),
                UpdateStatus::Checking => ("checking", None, None, None, None, None),
                UpdateStatus::UpToDate { .. } => ("up_to_date", None, None, None, None, None),
                UpdateStatus::Available(u) => {
                    ("available", Some(u.manifest.version.to_string()), None, None, None, None)
                }
                UpdateStatus::Downloading {
                    update,
                    downloaded,
                    total,
                    ..
                } => (
                    "downloading",
                    Some(update.manifest.version.to_string()),
                    Some(*downloaded),
                    Some(*total),
                    None,
                    None,
                ),
                UpdateStatus::Ready {
                    update,
                    staged_path,
                } => (
                    "ready",
                    Some(update.manifest.version.to_string()),
                    None,
                    None,
                    None,
                    Some(staged_path.display().to_string()),
                ),
                UpdateStatus::Installing {
                    update,
                    staged_path,
                    ..
                } => (
                    "installing",
                    Some(update.manifest.version.to_string()),
                    None,
                    None,
                    None,
                    Some(staged_path.display().to_string()),
                ),
                UpdateStatus::Failed { reason, available } => (
                    "failed",
                    available.as_ref().map(|u| u.manifest.version.to_string()),
                    None,
                    None,
                    Some(reason.clone()),
                    None,
                ),
            };
        json!({
            "state": state_name,
            "installed": self.update.installed.to_string(),
            "available_version": available_version,
            "downloaded": downloaded,
            "total": total,
            "reason": reason,
            "staged_path": staged_path,
            "floor": self.update.persisted.floor(&self.update.target).map(|v| v.to_string()),
            "launch_confirmed": self.update.launch_confirmed,
            "marker": crate::update::package::TEST_MARKER,
        })
    }

    /// The requests that read the store's entries.
    fn handle_vault_request(&mut self, request: Request, reply: Reply) {
        match request {
            Request::ListLogins { url } => self.list_logins(&url, reply),
            Request::Fill { url, path } => self.begin_fill(&url, path, reply),
            Request::WebauthnGet {
                origin,
                client_data_json,
                options,
            } => self.begin_sign_in(origin, &client_data_json, options, reply),
            Request::WebauthnCreate {
                origin,
                client_data_json,
                options,
            } => self.begin_create(origin, &client_data_json, options, reply),
            // Answered by handle_browser_request before the store is read.
            Request::Hello { .. } | Request::Status | Request::Show | Request::Cancel { .. } => {
                reply.err(code::BAD_REQUEST, "Not a store request.")
            }
            #[cfg(feature = "update-test")]
            Request::UpdateTest { .. } => reply.err(code::BAD_REQUEST, "Not a store request."),
        }
    }

    fn has_vault(&self) -> bool {
        self.store_dir.is_some() && self.onboarding.is_none()
    }

    fn browser_status(&self) -> serde_json::Value {
        json!({
            "protocol": super::protocol::PROTOCOL_VERSION,
            "version": env!("CARGO_PKG_VERSION"),
            "vault": self.has_vault(),
            "locked": self.is_locked(),
            "entries": self.entries.len(),
        })
    }

    /// Entries for the page at `url`: logins whose path or URL names its site. Standalone
    /// passkey entries aren't logins and are left out.
    fn login_paths(&self, url: &str) -> Vec<String> {
        let (Some(host), Some(dir)) = (url_host(url), self.store_dir.as_deref()) else {
            return Vec::new();
        };
        let folder = format!("{PASSKEY_FOLDER}/");
        self.site_index
            .store(dir)
            .cloned()
            .unwrap_or_default()
            .login_candidates(&host, &self.entries)
            .into_iter()
            .filter(|p| !p.starts_with(&folder))
            .collect()
    }

    fn list_logins(&self, url: &str, reply: Reply) {
        let index = self
            .store_dir
            .as_deref()
            .and_then(|d| self.site_index.store(d));
        let logins: Vec<_> = self
            .login_paths(url)
            .into_iter()
            .filter_map(|path| {
                let meta = self.entries.iter().find(|e| e.path == path)?;
                let record = index.and_then(|i| i.entries.get(&path));
                let username = record.and_then(|r| r.username.clone());
                // Unknown (null) until passGUI has read the entry.
                let otp = record.map(|r| r.otp);
                Some(json!({
                    "path": path,
                    "name": meta.name,
                    "folder": meta.folder,
                    "username": username,
                    "otp": otp,
                }))
            })
            .collect();
        reply.ok(json!({ "logins": logins, "locked": self.is_locked() }));
    }

    fn begin_fill(&mut self, url: &str, path: String, reply: Reply) {
        // The extension only offers matching entries; passGUI refuses any other, so a page can
        // never have another site's password sent to it.
        if !self.login_paths(url).contains(&path) {
            return reply.err(code::NOT_FOUND, "That entry isn't for this site.");
        }
        self.touch();
        self.request_decrypt(WorkerRequest::Fill { path, reply });
    }

    fn begin_sign_in(
        &mut self,
        origin: String,
        client_data: &str,
        options: RequestOptions,
        reply: Reply,
    ) {
        if self.passkey_prompt.is_some() {
            return reply.err(code::BUSY, "Another passkey request is waiting in passGUI.");
        }
        let (rp_id, client_data_hash) = match checked(
            &origin,
            options.rp_id.as_deref(),
            client_data,
            "webauthn.get",
        ) {
            Ok(v) => v,
            Err((c, m)) => return reply.err(c, m),
        };
        let allow: Vec<String> = options
            .allow_credentials
            .iter()
            .map(|c| c.id.clone())
            .collect();
        let index = self
            .store_dir
            .as_deref()
            .and_then(|d| self.site_index.store(d))
            .cloned()
            .unwrap_or_default();
        let accounts: Vec<PasskeyCandidate> = index
            .passkey_candidates(&rp_id, &self.entries)
            .into_iter()
            .filter(|c| {
                allow.is_empty()
                    || c.credential_id
                        .as_deref()
                        .is_none_or(|id| allow.iter().any(|a| same_credential(a, id)))
            })
            .collect();
        if accounts.is_empty() {
            return reply.err(
                code::NO_CREDENTIALS,
                "passGUI has no passkey for this site.",
            );
        }
        self.open_prompt(PasskeyPrompt {
            reply,
            origin,
            rp_id,
            client_data_hash,
            kind: PromptKind::SignIn {
                accounts,
                selected: 0,
                allow,
            },
            deadline: deadline(options.timeout),
        });
    }

    fn begin_create(
        &mut self,
        origin: String,
        client_data: &str,
        options: CreationOptions,
        reply: Reply,
    ) {
        if self.passkey_prompt.is_some() {
            return reply.err(code::BUSY, "Another passkey request is waiting in passGUI.");
        }
        let (rp_id, client_data_hash) = match checked(
            &origin,
            options.rp.id.as_deref(),
            client_data,
            "webauthn.create",
        ) {
            Ok(v) => v,
            Err((c, m)) => return reply.err(c, m),
        };
        let Some(user_handle) = unb64(&options.user.id).filter(|h| (1..=64).contains(&h.len()))
        else {
            return reply.err(code::BAD_REQUEST, "The site sent an invalid user handle.");
        };
        let algorithms = options.algorithms();
        if Algorithm::negotiate(&algorithms).is_none() {
            return reply.err(
                code::NOT_SUPPORTED,
                "The site accepts no algorithm passGUI supports.",
            );
        }
        let index = self
            .store_dir
            .as_deref()
            .and_then(|d| self.site_index.store(d))
            .cloned()
            .unwrap_or_default();
        let deadline = deadline(options.timeout);

        let excluded = options
            .exclude_credentials
            .iter()
            .find_map(|c| {
                index.entries.iter().find(|(_, e)| {
                    e.passkey
                        .as_ref()
                        .is_some_and(|p| same_credential(&p.credential_id, &c.id))
                })
            })
            .map(|(path, _)| path.clone());
        if let Some(path) = excluded {
            return self.open_prompt(PasskeyPrompt {
                reply,
                origin,
                rp_id,
                client_data_hash,
                kind: PromptKind::Excluded { path },
                deadline,
            });
        }

        let user_name = non_empty(options.user.name);
        let user_display_name = non_empty(options.user.display_name);
        // Logins for the site that hold no passkey yet can take this one.
        let folder = format!("{PASSKEY_FOLDER}/");
        let mut targets: Vec<CreateTarget> = index
            .login_candidates(&rp_id, &self.entries)
            .into_iter()
            .filter(|p| !p.starts_with(&folder))
            .filter(|p| index.entries.get(p).is_none_or(|r| r.passkey.is_none()))
            .map(CreateTarget::Attach)
            .collect();
        let new_path = self.new_passkey_path(
            &rp_id,
            user_name.as_deref().or(user_display_name.as_deref()),
        );
        targets.push(CreateTarget::NewEntry(new_path));
        // An existing login for the same account takes it; otherwise a new entry does.
        let selected = targets
            .iter()
            .position(|t| {
                matches!(t, CreateTarget::Attach(p)
                    if user_name.is_some() && index.entries.get(p).and_then(|r| r.username.as_ref()) == user_name.as_ref())
            })
            .unwrap_or(targets.len() - 1);
        self.open_prompt(PasskeyPrompt {
            reply,
            origin,
            rp_id,
            client_data_hash,
            kind: PromptKind::Create(Box::new(NewPasskey {
                rp_name: non_empty(options.rp.name),
                user_handle,
                user_name,
                user_display_name,
                algorithms,
                targets,
                selected,
            })),
            deadline,
        });
    }

    /// `passkeys/<rpId>/<account>`, made unique among the store's entries.
    pub fn new_passkey_path(&self, rp_id: &str, account: Option<&str>) -> String {
        unique_passkey_path(rp_id, account, |p| self.entries.iter().any(|e| e.path == p))
    }

    fn open_prompt(&mut self, prompt: PasskeyPrompt) {
        self.passkey_prompt = Some(prompt);
        self.wants_window = true;
        self.touch();
    }

    /// The prompt's primary button: sign in, store the new passkey, or (for an excluded
    /// passkey) tell the site the account already has one.
    pub fn approve_passkey(&mut self) {
        let Some(prompt) = self.passkey_prompt.take() else {
            return;
        };
        let verification = Verification {
            user_verified: true,
            backed_up: self.git_status.has_upstream,
        };
        let site = origin::registrable_domain(&prompt.rp_id)
            .unwrap_or(&prompt.rp_id)
            .to_owned();
        match prompt.kind {
            PromptKind::SignIn {
                accounts,
                selected,
                allow,
            } => {
                let Some(account) = accounts.into_iter().nth(selected) else {
                    return;
                };
                self.request_decrypt(WorkerRequest::PasskeySignIn(Box::new(
                    super::work::SignIn {
                        path: account.path,
                        rp_id: prompt.rp_id,
                        client_data_hash: prompt.client_data_hash,
                        allow,
                        verification,
                        confirm: format!("sign in to {site} with a passkey"),
                        deadline: prompt.deadline,
                        touch_id: self.passkey_touch_id,
                        reply: prompt.reply,
                    },
                )));
            }
            PromptKind::Create(np) => {
                let NewPasskey {
                    rp_name,
                    user_handle,
                    user_name,
                    user_display_name,
                    algorithms,
                    mut targets,
                    selected,
                } = *np;
                if selected >= targets.len() {
                    return;
                }
                let target = targets.swap_remove(selected);
                self.request_decrypt(WorkerRequest::PasskeyCreate(Box::new(
                    super::work::Creation {
                        target,
                        rp_id: prompt.rp_id,
                        rp_name,
                        user_handle,
                        user_name,
                        user_display_name,
                        algorithms,
                        client_data_hash: prompt.client_data_hash,
                        verification,
                        confirm: format!("save a passkey for {site}"),
                        deadline: prompt.deadline,
                        touch_id: self.passkey_touch_id,
                        reply: prompt.reply,
                    },
                )));
            }
            PromptKind::Excluded { .. } => prompt.reply.err(
                code::INVALID_STATE,
                "passGUI already holds a passkey for this account.",
            ),
        }
    }

    pub fn deny_passkey(&mut self) {
        if let Some(prompt) = self.passkey_prompt.take() {
            prompt
                .reply
                .err(code::NOT_ALLOWED, "You declined in passGUI.");
        }
    }

    /// "Use another device": the browser's own WebAuthn sheet takes over.
    pub fn passkey_fallback(&mut self) {
        if let Some(prompt) = self.passkey_prompt.take() {
            prompt
                .reply
                .err(code::FALLBACK, "Use another device or security key.");
        }
    }

    pub fn select_passkey_option(&mut self, index: usize) {
        match self.passkey_prompt.as_mut().map(|p| &mut p.kind) {
            Some(PromptKind::SignIn {
                accounts, selected, ..
            }) if index < accounts.len() => *selected = index,
            Some(PromptKind::Create(np)) if index < np.targets.len() => np.selected = index,
            _ => {}
        }
    }

    /// Drops a prompt nobody answered in time; the browser hears `not_allowed`.
    pub(crate) fn expire_passkey_prompt(&mut self) -> bool {
        if self
            .passkey_prompt
            .as_ref()
            .is_some_and(|p| Instant::now() >= p.deadline)
        {
            self.passkey_prompt = None;
            self.set_toast("The passkey request timed out", true);
            return true;
        }
        false
    }
}

/// The checked rpId and the `clientDataJSON` hash of a WebAuthn request.
fn checked(
    origin: &str,
    rp_id: Option<&str>,
    client_data_b64: &str,
    kind: &str,
) -> Result<(String, [u8; 32]), (&'static str, String)> {
    let rp_id =
        origin::effective_rp_id(origin, rp_id).map_err(|e| (code::SECURITY, e.to_string()))?;
    let client_data = unb64(client_data_b64).ok_or((
        code::BAD_REQUEST,
        "clientDataJSON isn't base64url".to_owned(),
    ))?;
    let hash = origin::check_client_data(&client_data, kind, origin)
        .map_err(|e| (code::BAD_REQUEST, e.to_string()))?;
    Ok((rp_id, hash))
}

fn deadline(timeout_ms: Option<u64>) -> Instant {
    let timeout = timeout_ms
        .map(Duration::from_millis)
        .unwrap_or(DEFAULT_TIMEOUT)
        .clamp(MIN_TIMEOUT, MAX_TIMEOUT);
    Instant::now() + timeout
}

/// A name the site sent, on one line: control characters become spaces (the entry's
/// serializer does the same, so a line break can't add a line to the entry either way).
fn non_empty(s: Option<String>) -> Option<String> {
    s.map(|s| {
        s.chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect::<String>()
            .trim()
            .to_owned()
    })
    .filter(|s| !s.is_empty())
}

/// Two base64url credential IDs name the same credential (padding and all).
pub fn same_credential(a: &str, b: &str) -> bool {
    match (unb64(a), unb64(b)) {
        (Some(a), Some(b)) => !a.is_empty() && a == b,
        _ => false,
    }
}

impl AppState {
    /// Settings → Browser integration → Install: lets every browser in use start passGUI's host.
    pub fn install_browser_hosts(&mut self) {
        use super::hosts;
        let result = hosts::home_dir()
            .ok_or_else(|| "$HOME isn't set".to_owned())
            .and_then(|home| {
                hosts::host_binary(&home).and_then(|host| hosts::install(&home, &host))
            });
        match result {
            Ok(names) => self.set_toast(
                format!("passGUI can now be reached from {}", names.join(", ")),
                false,
            ),
            Err(e) => self.set_toast(e, true),
        }
        self.browser_setup = hosts::setup();
    }

    pub fn uninstall_browser_hosts(&mut self) {
        use super::hosts;
        let result = hosts::home_dir()
            .ok_or_else(|| "$HOME isn't set".to_owned())
            .and_then(|home| hosts::uninstall(&home));
        match result {
            Ok(names) if names.is_empty() => self.set_toast("No browser had passGUI's host", false),
            Ok(names) => self.set_toast(
                format!("Removed passGUI's host from {}", names.join(", ")),
                false,
            ),
            Err(e) => self.set_toast(e, true),
        }
        self.browser_setup = hosts::setup();
    }

    /// Settings → Browser integration → Set up… for one Flatpak browser: opens the explicit
    /// confirmation dialog showing the override diff and what the browser can request.
    pub fn open_flatpak_confirm(&mut self, app_id: &'static str) {
        if let Some(status) = self
            .browser_setup
            .flatpak
            .iter()
            .find(|f| f.app_id == app_id)
            .cloned()
        {
            self.modal = Some(crate::app_state::ModalState::ConfirmFlatpakBrowser(
                Box::new(status),
            ));
        }
    }

    /// Confirms the Flatpak override dialog and installs integration for that single browser.
    pub fn confirm_install_flatpak_browser(&mut self) {
        use super::flatpak::{self, FlatpakState, InstallExpectation};
        use super::hosts;
        let Some(crate::app_state::ModalState::ConfirmFlatpakBrowser(status)) = self.modal.take()
        else {
            return;
        };
        let expectation = InstallExpectation {
            uses_proxy: matches!(status.state, FlatpakState::Proxy { .. }),
            existing_override: status.existing_override.clone(),
        };
        let result = hosts::home_dir()
            .ok_or_else(|| "$HOME isn't set".to_owned())
            .and_then(|home| flatpak::install_flatpak(&home, status.app_id, Some(&expectation)));
        match result {
            Ok(outcome) => {
                let msg = if outcome.used_proxy {
                    format!("passGUI can now be reached from {}", outcome.browser.name)
                } else {
                    format!(
                        "Enabled {} — restart the browser to connect.",
                        outcome.browser.name
                    )
                };
                self.set_toast(msg, false);
            }
            Err(e) => self.set_toast(e, true),
        }
        self.browser_setup = hosts::setup();
        self.modal = Some(crate::app_state::ModalState::Settings);
    }

    /// Surgically removes passGUI's manifest and override tokens for a single Flatpak browser.
    pub fn uninstall_flatpak_browser(&mut self, app_id: &'static str) {
        use super::{flatpak, hosts};
        let result = hosts::home_dir()
            .ok_or_else(|| "$HOME isn't set".to_owned())
            .and_then(|home| flatpak::uninstall_flatpak(&home, app_id));
        match result {
            Ok(browser) => self.set_toast(
                format!("Removed passGUI integration from {}", browser.name),
                false,
            ),
            Err(e) => self.set_toast(e, true),
        }
        self.browser_setup = hosts::setup();
    }
}
