use crate::config::{AppConfig, ThemeMode, VaultKind};
use crate::generator::{
    PassphraseOptions, PasswordOptions, generate_passphrase, generate_password,
};
use crate::orkestia::state::OrkestiaDialog;
use crate::pass_format::ParsedEntry;
use crate::site_index::{SiteIndex, StoreIndex};
use crate::unlock::{Passphrase, UnlockError, UnlockMode, UnlockStatus};
use crate::vault::{
    FolderCount, GitStatus, GrepMatch, PassBackend, SortMode, VaultEntryMeta, build_folder_tree,
    filter_and_sort_entries,
};
use crate::worker::{Backends, VaultWorker, WorkerRequest, WorkerResponse};
use rune::{SecretCopy, TextEdit, Tx};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GeneratorMode {
    Password,
    Passphrase,
}

#[derive(Clone, Debug)]
pub struct Toast {
    pub message: String,
    pub is_error: bool,
    pub expires_at: Instant,
}

#[derive(Clone, Debug)]
pub struct EditorModal {
    pub is_new: bool,
    pub original_path: Option<String>,
    pub raw_mode: bool,
    pub path: TextEdit,
    pub username: TextEdit,
    pub password: TextEdit,
    pub url: TextEdit,
    pub totp: TextEdit,
    pub notes: TextEdit,
    pub raw_body: TextEdit,
    /// The entry being edited. Fields mode only edits five of its fields; the rest (identity,
    /// card, SSH, custom fields, extra URLs, passkey) are written back from here unchanged.
    pub base: Option<Box<ParsedEntry>>,
}

impl EditorModal {
    pub fn new_entry(default_folder: Option<&str>) -> Self {
        let initial_path = default_folder
            .filter(|f| !f.is_empty())
            .map(|f| format!("{f}/"))
            .unwrap_or_default();
        Self {
            is_new: true,
            original_path: None,
            raw_mode: false,
            path: TextEdit::new(&initial_path),
            username: TextEdit::new(""),
            password: TextEdit::new(""),
            url: TextEdit::new(""),
            totp: TextEdit::new(""),
            notes: TextEdit::new(""),
            raw_body: TextEdit::new(""),
            base: None,
        }
    }

    pub fn from_existing(path: &str, entry: &ParsedEntry) -> Self {
        Self {
            is_new: false,
            original_path: Some(path.to_owned()),
            raw_mode: false,
            path: TextEdit::new(path),
            username: TextEdit::new(entry.username.as_deref().unwrap_or("")),
            password: TextEdit::new(entry.secret.as_str()),
            url: TextEdit::new(entry.urls.first().map(String::as_str).unwrap_or("")),
            totp: TextEdit::new(entry.totp.as_deref().map(String::as_str).unwrap_or("")),
            notes: TextEdit::new(&entry.notes),
            raw_body: TextEdit::new(entry.raw.as_str()),
            base: Some(Box::new(entry.clone())),
        }
    }

    pub fn build_content(&self) -> Zeroizing<String> {
        if self.raw_mode {
            let mut body = self.raw_body.text.clone();
            if !body.ends_with('\n') {
                body.push('\n');
            }
            return Zeroizing::new(body);
        }
        let mut entry = match &self.base {
            Some(base) => (**base).clone(),
            None => ParsedEntry::parse(""),
        };
        entry.secret = Zeroizing::new(self.password.text.clone());
        let user = self.username.text.trim();
        entry.username = (!user.is_empty()).then(|| user.to_owned());
        // The editor shows the first URL only; the others are kept.
        let url = self.url.text.trim();
        match (url.is_empty(), entry.urls.is_empty()) {
            (false, true) => entry.urls.push(url.to_owned()),
            (false, false) => entry.urls[0] = url.to_owned(),
            (true, false) => {
                entry.urls.remove(0);
            }
            (true, true) => {}
        }
        let totp = self.totp.text.trim();
        entry.totp = (!totp.is_empty()).then(|| Zeroizing::new(totp.to_owned()));
        entry.notes = self.notes.text.clone();
        entry.serialize()
    }
}

#[derive(Clone, Debug)]
pub struct GeneratorModal {
    pub mode: GeneratorMode,
    pub pw_opts: PasswordOptions,
    pub phrase_opts: PassphraseOptions,
    pub preview: Zeroizing<String>,
}

impl GeneratorModal {
    pub fn new(pw_opts: PasswordOptions, phrase_opts: PassphraseOptions) -> Self {
        let preview = generate_password(&pw_opts);
        Self {
            mode: GeneratorMode::Password,
            pw_opts,
            phrase_opts,
            preview,
        }
    }

    pub fn regenerate(&mut self) {
        self.preview = match self.mode {
            GeneratorMode::Password => generate_password(&self.pw_opts),
            GeneratorMode::Passphrase => generate_passphrase(&self.phrase_opts),
        };
    }
}

#[derive(Clone, Debug)]
pub struct RenameModal {
    pub old_path: String,
    pub new_path: TextEdit,
    pub duplicate: bool,
}

/// Explains that the desktop keyring unlocks the vault and offers to ask for the passphrase
/// instead, which takes the passphrase once to prove it's known.
#[derive(Clone, Debug)]
pub struct KeyringModal {
    pub passphrase: TextEdit,
    pub checking: bool,
    /// Wrong passphrases so far: each one replays the field's shake.
    pub failures: u32,
    pub error: Option<String>,
}

impl KeyringModal {
    pub fn new() -> Self {
        Self {
            passphrase: TextEdit::new("").secure(),
            checking: false,
            failures: 0,
            error: None,
        }
    }
}

impl Default for KeyringModal {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Debug)]
pub enum ModalState {
    Editor(Box<EditorModal>),
    Generator(GeneratorModal),
    ConfirmDelete {
        path: String,
    },
    Rename(Box<RenameModal>),
    Settings,
    Keyring(Box<KeyringModal>),
    RenamePasskey(Box<RenamePasskeyModal>),
    ConfirmDeletePasskey {
        path: String,
    },
    /// What an import file holds, waiting for the user's go ([`crate::transfer`]).
    ImportPasskeys(Box<crate::transfer::ImportPreview>),
    /// The warning before writing passkeys to an unencrypted file: one entry's, or all.
    ExportPasskeys {
        single: Option<String>,
    },
    /// Per-browser Flatpak override confirmation: shows the exact override diff and protocol scope.
    ConfirmFlatpakBrowser(Box<crate::browser::flatpak::FlatpakStatus>),
    /// The Orkestia Vault's screen: connecting, a secret's editor, its access, a confirmation.
    Orkestia(Box<OrkestiaDialog>),
    /// Automatic update details, download progress, and install/manual handoff actions.
    Update,
}

#[derive(Clone, Debug)]
pub struct RenamePasskeyModal {
    pub path: String,
    pub name: TextEdit,
}

/// passGUI's lock screen, up while the store's key waits for its passphrase.
pub struct LockScreen {
    pub passphrase: TextEdit,
    /// gpg is checking the passphrase.
    pub checking: bool,
    /// Wrong passphrases so far: each one replays the shake.
    pub failures: u32,
    /// The passphrase was right: the lock plays its opening, then lifts.
    pub opening: bool,
    /// Frame time of the opening's first poll, which starts its clock.
    pub opening_t0: Option<f64>,
    /// A request that found the key locked, sent again once it opens.
    pub pending: Option<Box<WorkerRequest>>,
    /// Something of the pass store waits for the passphrase. The Orkestia Vault's screen is
    /// covered only then.
    pub needed: bool,
}

impl LockScreen {
    pub fn new() -> Self {
        Self {
            passphrase: TextEdit::new("").secure(),
            checking: false,
            failures: 0,
            opening: false,
            opening_t0: None,
            pending: None,
            needed: false,
        }
    }
}

impl Default for LockScreen {
    fn default() -> Self {
        Self::new()
    }
}

pub struct AppState {
    pub store_dir_display: String,
    pub config: AppConfig,
    pub entries: Vec<VaultEntryMeta>,
    pub folders: Vec<FolderCount>,
    pub filtered_indices: Vec<usize>,
    pub selected_folder: Option<String>,
    pub search: TextEdit,
    pub sort_mode: SortMode,
    pub selected_path: Option<String>,
    pub active_entry: Option<ParsedEntry>,
    pub decrypting: bool,
    pub show_raw: bool,
    pub password_revealed: bool,
    pub deep_search_active: bool,
    pub deep_search_results: Vec<GrepMatch>,
    pub git_status: GitStatus,
    pub modal: Option<ModalState>,
    pub toast: Option<Toast>,
    pub clipboard_secret: Option<(SecretCopy, Instant, u64)>,
    pub last_activity: Instant,
    pub list_scroll_start: usize,
    pub focus_search_pending: bool,
    pub worker: Option<VaultWorker>,
    /// Without a worker (tests), requests run here, with API keys kept in memory.
    pub sync_backend: Option<Backends>,
    /// The vault open: the pass store, or the Orkestia Vault.
    pub vault_kind: VaultKind,
    /// The Orkestia Vault's connection form, and what's open of it.
    pub orkestia: crate::orkestia::state::OrkestiaState,
    /// Approving a passkey also takes Touch ID where the Mac has it. Tests turn it off: a
    /// Mac running them would otherwise wait on the system sheet.
    pub passkey_touch_id: bool,
    /// The launch splash is covering the window (windowed launches only).
    pub splash: bool,
    /// Frame time of the splash's first poll, which starts its clock.
    pub splash_t0: Option<f64>,
    /// How the store's key unlocks; decides whether passGUI has a lock screen.
    pub unlock: UnlockStatus,
    /// The lock screen, while it's up.
    pub lock: Option<LockScreen>,
    /// The next unlock check puts the lock screen up if the key needs a typed passphrase: at
    /// launch, and after a lock.
    pub lock_on_check: bool,
    /// The lock screen has to be seen to answer a request: the tray and the worker's wake-up
    /// open the window.
    pub wants_window: bool,
    /// The sidebar is slid in over the panes (layouts too narrow to keep it docked).
    pub sidebar_open: bool,
    /// An un-maximize was requested and the window hasn't confirmed it yet.
    pub unmaximize_pending: bool,
    /// The onboarding, while it's up: covers the window until a vault is set up.
    pub onboarding: Option<Box<crate::onboarding::Onboarding>>,
    /// The open store; `None` for the demo vault, which keeps no site index.
    pub store_dir: Option<std::path::PathBuf>,
    /// What entries are for (URL hosts, passkeys), kept as they are decrypted and saved.
    pub site_index: SiteIndex,
    /// A browser's passkey request, waiting for the user ([`crate::browser`]).
    pub passkey_prompt: Option<crate::browser::requests::PasskeyPrompt>,
    /// What the passkey import, export or index rebuild in progress is doing.
    pub passkey_job: Option<&'static str>,
    /// The browsers found and registered with, as of the last time Settings opened.
    pub browser_setup: crate::browser::hosts::Setup,
    /// Where `config.json` and `sites.json` live. `None` keeps them in memory (demo mode and
    /// tests); `Some(dir)` loads and saves there.
    pub config_dir: Option<PathBuf>,
    /// Automatic update state machine and persisted floors.
    pub update: crate::update::worker::AppUpdate,
}

impl AppState {
    pub fn new(
        backend: PassBackend,
        worker: Option<VaultWorker>,
        config_dir: Option<PathBuf>,
    ) -> Self {
        let store_dir_display = backend.store_dir().display().to_string();
        let store_dir = Some(backend.store_dir().to_path_buf());
        let backend_for_check = backend.clone();
        let config = config_dir
            .as_deref()
            .map(|d| AppConfig::load_from(&d.join("config.json")))
            .unwrap_or_default();
        let site_index = config_dir
            .as_deref()
            .map(|d| SiteIndex::load_from(&d.join("sites.json")))
            .unwrap_or_default();
        let update = crate::update::worker::AppUpdate::load(config_dir.as_deref());
        let launch_orkestia = config.orkestia_at_launch().cloned();
        let sync_backend = if worker.is_none() {
            Some(Backends::new(backend, crate::orkestia::KeyStore::memory()))
        } else {
            None
        };
        let mut state = Self {
            store_dir_display,
            config,
            entries: Vec::new(),
            folders: Vec::new(),
            filtered_indices: Vec::new(),
            selected_folder: None,
            search: TextEdit::new(""),
            sort_mode: SortMode::NameAsc,
            selected_path: None,
            active_entry: None,
            decrypting: false,
            show_raw: false,
            password_revealed: false,
            deep_search_active: false,
            deep_search_results: Vec::new(),
            git_status: GitStatus::default(),
            modal: None,
            toast: None,
            clipboard_secret: None,
            last_activity: Instant::now(),
            list_scroll_start: 0,
            focus_search_pending: false,
            worker,
            sync_backend,
            vault_kind: VaultKind::Pass,
            orkestia: Default::default(),
            passkey_touch_id: true,
            splash: false,
            splash_t0: None,
            unlock: UnlockStatus::default(),
            lock: None,
            lock_on_check: true,
            wants_window: false,
            sidebar_open: false,
            unmaximize_pending: false,
            onboarding: None,
            store_dir,
            site_index,
            passkey_prompt: None,
            passkey_job: None,
            browser_setup: crate::browser::hosts::Setup::default(),
            config_dir,
            update,
        };
        if let Some(conn) = launch_orkestia {
            state.open_orkestia(conn);
        }
        // Someone who opens the Orkestia Vault may have no pass store: no setup to offer them.
        let needs_setup = !state.is_orkestia() && crate::onboarding::needed(&backend_for_check);
        state.request(WorkerRequest::RefreshVault);
        state.request(WorkerRequest::CheckUnlock);
        if needs_setup {
            state.open_onboarding(false);
        }
        state
    }

    /// Synthetic demo vault for deterministic headless visual snapshots (zero real user data).
    /// The demo's login with a passkey attached, for `--snap` scenes and UI tests.
    pub const DEMO_PASSKEY_ENTRY: &'static str = "V4ult-Demo!Pass#2026\nlogin: demo@example.org\nurl: https://cloud.example.org/login\npasskeyRpId: cloud.example.org\npasskeyRpName: Acme Cloud\npasskeyUserName: demo@example.org\npasskeyUserHandle: ZGVtbw\npasskeyCredentialId: 3q2-7wABAgMEBQYHCAkKCw\npasskeyAlgorithm: ES256\npasskeyKey: not-a-real-key\npasskeyCreated: 2026-12-07T23:41:33Z\nnotes:\nDemo vault entry with a passkey.\n";

    pub fn demo(dark: bool) -> Self {
        let config = AppConfig {
            theme: if dark {
                ThemeMode::Dark
            } else {
                ThemeMode::Light
            },
            ..Default::default()
        };
        let entries = vec![
            VaultEntryMeta {
                path: "work/acme-cloud".into(),
                name: "acme-cloud".into(),
                folder: "work".into(),
                modified_unix: 1_760_000_000,
            },
            VaultEntryMeta {
                path: "work/ci-deploy-key".into(),
                name: "ci-deploy-key".into(),
                folder: "work".into(),
                modified_unix: 1_759_900_000,
            },
            VaultEntryMeta {
                path: "personal/example-mail".into(),
                name: "example-mail".into(),
                folder: "personal".into(),
                modified_unix: 1_759_800_000,
            },
            VaultEntryMeta {
                path: "finance/sample-card".into(),
                name: "sample-card".into(),
                folder: "finance".into(),
                modified_unix: 1_759_700_000,
            },
            VaultEntryMeta {
                path: "notes/recovery-codes".into(),
                name: "recovery-codes".into(),
                folder: "notes".into(),
                modified_unix: 1_759_600_000,
            },
        ];
        let folders = build_folder_tree(&entries);
        let filtered_indices = filter_and_sort_entries(&entries, None, "", SortMode::NameAsc);
        let sample_raw = "V4ult-Demo!Pass#2026\nlogin: demo@example.org\nurl: https://cloud.example.org/login\notpauth://totp/AcmeCloud:demo?secret=JBSWY3DPEHPK3PXP&issuer=AcmeCloud\nregion: us-east-1\nnotes:\nDemo vault entry for headless UI snapshot.\n";
        let active_entry = Some(ParsedEntry::parse(sample_raw));

        Self {
            store_dir_display: "~/.password-store (demo)".into(),
            config,
            entries,
            folders,
            filtered_indices,
            selected_folder: None,
            search: TextEdit::new(""),
            sort_mode: SortMode::NameAsc,
            selected_path: Some("work/acme-cloud".into()),
            active_entry,
            decrypting: false,
            show_raw: false,
            password_revealed: false,
            deep_search_active: false,
            deep_search_results: Vec::new(),
            git_status: GitStatus {
                is_repo: true,
                branch: "main".into(),
                dirty_count: 0,
                ahead: 0,
                behind: 0,
                has_upstream: true,
            },
            modal: None,
            toast: None,
            clipboard_secret: None,
            last_activity: Instant::now(),
            list_scroll_start: 0,
            focus_search_pending: false,
            worker: None,
            sync_backend: None,
            vault_kind: VaultKind::Pass,
            orkestia: Default::default(),
            passkey_touch_id: true,
            splash: false,
            splash_t0: None,
            unlock: UnlockStatus::default(),
            lock: None,
            lock_on_check: false,
            wants_window: false,
            sidebar_open: false,
            unmaximize_pending: false,
            onboarding: None,
            store_dir: None,
            site_index: SiteIndex::default(),
            passkey_prompt: None,
            passkey_job: None,
            browser_setup: crate::browser::hosts::Setup::default(),
            config_dir: None,
            update: crate::update::worker::AppUpdate::for_demo(),
        }
    }

    pub fn is_dark(&self, system_dark: bool) -> bool {
        match self.config.theme {
            ThemeMode::System => system_dark,
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
        }
    }

    pub(crate) fn set_entries(&mut self, list: Vec<VaultEntryMeta>) {
        self.entries = list;
        self.folders = build_folder_tree(&self.entries);
        self.rebuild_filter();
        let entries = std::mem::take(&mut self.entries);
        self.update_site_index(|idx| idx.retain_existing(&entries));
        self.entries = entries;
    }

    /// Re-reads the store's entry names when they changed on disk (`pass insert` in a
    /// terminal, `pass git pull`), so the browser sees them without a refresh. A filesystem
    /// walk: nothing is decrypted.
    pub fn resync_entries(&mut self) {
        let Some(dir) = self.store_dir.as_deref() else {
            return;
        };
        if let Ok(list) = crate::vault::list_store(dir)
            && list != self.entries
        {
            self.set_entries(list);
        }
    }

    pub fn dismiss_splash(&mut self) {
        self.splash = false;
        self.splash_t0 = None;
    }

    pub fn touch(&mut self) {
        self.last_activity = Instant::now();
    }

    /// Opens Settings, with what it shows about the browsers read afresh.
    pub fn open_settings(&mut self) {
        if self.store_dir.is_some() {
            self.browser_setup = crate::browser::hosts::setup();
        }
        self.modal = Some(ModalState::Settings);
    }

    pub fn set_toast(&mut self, message: impl Into<String>, is_error: bool) {
        self.toast = Some(Toast {
            message: message.into(),
            is_error,
            expires_at: Instant::now() + Duration::from_secs(4),
        });
    }

    pub fn rebuild_filter(&mut self) {
        self.filtered_indices = filter_and_sort_entries(
            &self.entries,
            self.selected_folder.as_deref(),
            &self.search.text,
            self.sort_mode,
        );
        if self.list_scroll_start >= self.filtered_indices.len() {
            self.list_scroll_start = 0;
        }
    }

    /// Sends a request that decrypts. When the key needs a typed passphrase, it waits for the
    /// lock screen while that's up, and the worker hands it back if gpg-agent has forgotten the
    /// passphrase meanwhile.
    pub fn request_decrypt(&mut self, req: WorkerRequest) {
        if self.unlock.mode != UnlockMode::Passphrase {
            return self.request(req);
        }
        if self.is_locked() {
            if let Some(lock) = self.lock.as_mut() {
                lock.pending = Some(Box::new(req));
                lock.needed = true;
            }
            self.wants_window = true;
            return;
        }
        let keygrips = self.unlock.keygrips.clone();
        self.request(WorkerRequest::Guarded {
            keygrips,
            request: Box::new(req),
        });
    }

    /// The lock screen is up and hasn't been opened yet.
    pub fn is_locked(&self) -> bool {
        self.lock.as_ref().is_some_and(|l| !l.opening)
    }

    /// The lock screen is over the window. Its passphrase is the pass store's, so the Orkestia
    /// Vault's screen is covered only when something of pass needs it.
    pub fn lock_covers(&self) -> bool {
        self.lock
            .as_ref()
            .is_some_and(|l| !self.is_orkestia() || l.needed)
    }

    /// Puts the lock screen up (or keeps the one that's up), hiding everything decrypted.
    fn engage_lock(&mut self) {
        // The Orkestia Vault's dialogs hold nothing of pass, and the lock doesn't cover them.
        if !(self.is_orkestia() && self.orkestia_dialog().is_some()) {
            self.modal = None;
        }
        self.active_entry = None;
        self.password_revealed = false;
        self.show_raw = false;
        if !self.is_locked() {
            self.lock = Some(LockScreen::new());
        }
    }

    /// Return on the lock screen: has gpg check the passphrase typed there.
    pub fn submit_unlock(&mut self) {
        let Some(lock) = self.lock.as_mut() else {
            return;
        };
        if lock.checking || lock.opening || lock.passphrase.text.is_empty() {
            return;
        }
        lock.checking = true;
        let passphrase = Passphrase::new(&lock.passphrase.text);
        let status = self.unlock.clone();
        self.request(WorkerRequest::Unlock { status, passphrase });
    }

    /// Called once the lock screen's opening has played.
    pub fn finish_unlock(&mut self) {
        if self.lock.as_ref().is_some_and(|l| l.opening) {
            self.lock = None;
        }
    }

    fn unlock_finished(&mut self, result: Result<(), UnlockError>, tx: Option<&mut Tx>) {
        let Some(lock) = self.lock.as_mut() else {
            return;
        };
        lock.checking = false;
        match result {
            Ok(()) => {
                lock.opening = true;
                lock.opening_t0 = None;
                let pending = lock.pending.take();
                if let Some(tx) = tx {
                    tx.animated();
                    tx.request_poll();
                }
                self.touch();
                if let Some(req) = pending {
                    self.request_decrypt(*req);
                }
            }
            Err(UnlockError::WrongPassphrase) => {
                lock.failures += 1;
                lock.passphrase = TextEdit::new("").secure();
                if let Some(tx) = tx {
                    tx.animated();
                    tx.focus(crate::ui::lock::PASSPHRASE_KEY, false);
                }
            }
            Err(UnlockError::Failed(e)) => self.set_toast(format!("Unlock failed: {e}"), true),
        }
    }

    pub fn open_keyring_modal(&mut self) {
        self.modal = Some(ModalState::Keyring(Box::default()));
    }

    /// "Ask for passphrase" in the keyring dialog.
    pub fn submit_require_passphrase(&mut self) {
        let Some(ModalState::Keyring(m)) = self.modal.as_mut() else {
            return;
        };
        if m.checking || m.passphrase.text.is_empty() {
            return;
        }
        m.checking = true;
        m.error = None;
        let passphrase = Passphrase::new(&m.passphrase.text);
        let status = self.unlock.clone();
        self.request(WorkerRequest::RequirePassphrase { status, passphrase });
    }

    fn require_passphrase_finished(
        &mut self,
        status: UnlockStatus,
        result: Result<(), UnlockError>,
        tx: Option<&mut Tx>,
    ) {
        self.unlock = status;
        let err = match result {
            Ok(()) => {
                if matches!(self.modal, Some(ModalState::Keyring(_))) {
                    self.modal = None;
                }
                self.set_toast("passGUI now asks for your GPG passphrase to unlock", false);
                return;
            }
            Err(e) => e,
        };
        let Some(ModalState::Keyring(m)) = self.modal.as_mut() else {
            self.set_toast(format!("Couldn't turn off keyring unlock: {err}"), true);
            return;
        };
        m.checking = false;
        match err {
            UnlockError::WrongPassphrase => {
                m.failures += 1;
                m.passphrase = TextEdit::new("").secure();
                m.error = Some("That passphrase doesn't unlock your GPG key.".to_owned());
                if let Some(tx) = tx {
                    tx.animated();
                    tx.focus(crate::ui::modals::KEYRING_PASSPHRASE_KEY, false);
                }
            }
            UnlockError::Failed(e) => m.error = Some(e),
        }
    }

    pub fn request(&mut self, req: WorkerRequest) {
        if let Some(worker) = &self.worker {
            worker.send(req);
        } else if let Some(mut backend) = self.sync_backend.take() {
            let resp = crate::worker::handle_request(&mut backend, req);
            // Back before the response is applied: applying it may send more requests.
            self.sync_backend = Some(backend);
            self.apply_response(resp, None);
        }
    }

    pub fn drain_worker(&mut self, mut tx: Option<&mut Tx>) -> bool {
        let responses = match &self.worker {
            Some(w) => w.drain(),
            None => return false,
        };
        if responses.is_empty() {
            return false;
        }
        for resp in responses {
            self.apply_response(resp, tx.as_deref_mut());
        }
        self.advance_pending_install(tx);
        true
    }

    /// Writes `config.json` inside [`Self::config_dir`], when one is configured.
    pub fn save_config(&self) {
        if let Some(dir) = self.config_dir.as_deref() {
            let _ = self.config.save_to(&dir.join("config.json"));
        }
    }

    /// Changes the open store's site index and saves it if anything changed.
    pub fn update_site_index(&mut self, change: impl FnOnce(&mut StoreIndex)) {
        let Some(dir) = self.store_dir.as_deref() else {
            return;
        };
        let store = self.site_index.store_mut(dir);
        let before = store.clone();
        change(store);
        if *store != before
            && let Some(cfg_dir) = self.config_dir.as_deref()
        {
            let _ = self.site_index.save_to(&cfg_dir.join("sites.json"));
        }
    }

    pub fn apply_response(&mut self, resp: WorkerResponse, tx: Option<&mut Tx>) {
        match resp {
            WorkerResponse::VaultRefreshed { entries, git } => {
                self.git_status = git;
                match entries {
                    Ok(list) => self.set_entries(list),
                    Err(e) => self.set_toast(format!("Failed to index vault: {e}"), true),
                }
            }
            WorkerResponse::EntryDecrypted { path, result } => {
                if self.selected_path.as_deref() == Some(path.as_str()) {
                    self.decrypting = false;
                    match result {
                        Ok(parsed) => {
                            let modified = self
                                .entries
                                .iter()
                                .find(|e| e.path == path)
                                .map_or(0, |e| e.modified_unix);
                            self.update_site_index(|idx| idx.record(&path, modified, &parsed));
                            self.active_entry = Some(*parsed);
                            self.password_revealed = false;
                            self.show_raw = false;
                            self.config.record_recent(&path);
                            self.save_config();
                        }
                        Err(e) => {
                            self.active_entry = None;
                            self.set_toast(format!("Decrypt failed: {e}"), true);
                        }
                    }
                }
            }
            WorkerResponse::QuickCopyReady { path, secret } => match secret {
                Ok(sec) => {
                    if let Some(tx) = tx {
                        self.copy_secret_text(
                            tx,
                            sec.as_str(),
                            &format!("Copied password for {path}"),
                        );
                    }
                    self.config.record_recent(&path);
                    self.save_config();
                }
                Err(e) => self.set_toast(format!("Copy failed: {e}"), true),
            },
            WorkerResponse::EntrySaved { path, result } => match result {
                Ok(()) => {
                    self.modal = None;
                    self.set_toast(format!("Saved {path}"), false);
                    self.selected_path = Some(path.clone());
                    self.decrypting = true;
                    self.request(WorkerRequest::RefreshVault);
                    self.request_decrypt(WorkerRequest::DecryptEntry { path });
                }
                Err(e) => self.set_toast(format!("Save failed: {e}"), true),
            },
            WorkerResponse::EntryRenamed {
                old_path,
                new_path,
                result,
            } => match result {
                Ok(()) => {
                    self.modal = None;
                    self.update_site_index(|idx| idx.rename(&old_path, &new_path));
                    self.set_toast(format!("Moved {old_path} -> {new_path}"), false);
                    self.selected_path = Some(new_path.clone());
                    self.request(WorkerRequest::RefreshVault);
                    self.request_decrypt(WorkerRequest::DecryptEntry { path: new_path });
                }
                Err(e) => self.set_toast(format!("Move failed: {e}"), true),
            },
            WorkerResponse::EntryDuplicated { dst_path, result } => match result {
                Ok(()) => {
                    self.modal = None;
                    self.set_toast(format!("Duplicated to {dst_path}"), false);
                    self.selected_path = Some(dst_path.clone());
                    self.request(WorkerRequest::RefreshVault);
                    self.request_decrypt(WorkerRequest::DecryptEntry { path: dst_path });
                }
                Err(e) => self.set_toast(format!("Duplicate failed: {e}"), true),
            },
            WorkerResponse::EntryDeleted { path, result } => match result {
                Ok(()) => {
                    self.modal = None;
                    self.update_site_index(|idx| idx.forget(&path));
                    if self.selected_path.as_deref() == Some(path.as_str()) {
                        self.selected_path = None;
                        self.active_entry = None;
                    }
                    self.set_toast(format!("Deleted {path}"), false);
                    self.request(WorkerRequest::RefreshVault);
                }
                Err(e) => self.set_toast(format!("Delete failed: {e}"), true),
            },
            WorkerResponse::Browser(outcome) => {
                if let Some(entry) = &outcome.entry {
                    self.update_site_index(|idx| {
                        idx.record(&outcome.path, outcome.modified_unix, entry)
                    });
                }
                if outcome.stored {
                    self.request(WorkerRequest::RefreshVault);
                    if self.selected_path.as_deref() == Some(outcome.path.as_str()) {
                        self.decrypting = true;
                        self.request_decrypt(WorkerRequest::DecryptEntry {
                            path: outcome.path.clone(),
                        });
                    }
                }
                self.set_toast(outcome.message, outcome.is_error);
            }
            WorkerResponse::PasskeysImported(report) => self.finish_import(report),
            WorkerResponse::PasskeysExported(report) => self.finish_export(report),
            WorkerResponse::IndexRebuilt(report) => self.finish_rebuild(report),
            WorkerResponse::DeepSearchDone { query, result } => match result {
                Ok(matches) => {
                    self.deep_search_active = true;
                    let count = matches.len();
                    self.deep_search_results = matches;
                    self.set_toast(format!("Deep search '{query}': {count} match(es)"), false);
                }
                Err(e) => self.set_toast(format!("Deep search failed: {e}"), true),
            },
            WorkerResponse::GitSyncDone { op, result, git } => {
                self.git_status = git;
                match result {
                    Ok(msg) => {
                        let summary = if msg.is_empty() { "up to date" } else { &msg };
                        self.set_toast(format!("git {op}: {summary}"), false);
                        if op == "pull" {
                            self.request(WorkerRequest::RefreshVault);
                        }
                    }
                    Err(e) => self.set_toast(format!("git {op} failed: {e}"), true),
                }
            }
            WorkerResponse::GpgLocked { result } => {
                if self.on_gpg_locked_for_update(tx) {
                    return;
                }
                if self.is_orkestia() && result.is_ok() {
                    self.set_toast("Password store locked and GPG cache cleared", false);
                    return;
                }
                match (result, self.unlock.mode) {
                    // The lock screen says it.
                    (Ok(()), UnlockMode::Passphrase) => {}
                    (Ok(()), UnlockMode::Keyring) => self.set_toast(
                        if cfg!(target_os = "macos") {
                            "Locked; Touch ID unlocks it on the next decrypt"
                        } else {
                            "Locked, but your desktop keyring will unlock it on the next decrypt"
                        },
                        false,
                    ),
                    (Ok(()), _) => self.set_toast("Vault locked and GPG cache cleared", false),
                    (Err(e), _) => self.set_toast(format!("Vault locked (gpg-agent: {e})"), false),
                }
            }
            WorkerResponse::UnlockChecked(status) => {
                self.unlock = status;
                if std::mem::take(&mut self.lock_on_check)
                    && self.unlock.mode == UnlockMode::Passphrase
                {
                    self.engage_lock();
                }
            }
            WorkerResponse::Unlocked { result } => self.unlock_finished(result, tx),
            WorkerResponse::PassphraseRequired { status, result } => {
                self.require_passphrase_finished(status, result, tx)
            }
            WorkerResponse::StoreSwitched { entries, git } => {
                self.apply_response(WorkerResponse::VaultRefreshed { entries, git }, tx);
            }
            WorkerResponse::Setup(resp) => self.apply_setup(resp, tx),
            WorkerResponse::Vault(resp) => self.apply_vault(resp, tx),
            WorkerResponse::Update(resp) => self.apply_update(resp, tx),
            WorkerResponse::PassphraseNeeded { retry } => {
                self.engage_lock();
                if let Some(lock) = self.lock.as_mut() {
                    lock.pending = Some(retry);
                    lock.needed = true;
                }
                self.wants_window = true;
                if let Some(tx) = tx {
                    tx.animated();
                }
            }
        }
    }

    pub fn select_entry(&mut self, path: String) {
        self.touch();
        self.selected_path = Some(path.clone());
        self.active_entry = None;
        self.password_revealed = false;
        self.show_raw = false;
        self.decrypting = true;
        self.request_decrypt(WorkerRequest::DecryptEntry { path });
    }

    /// Closes the open entry and wipes what was decrypted of it: the narrow layout's way back
    /// to the list.
    pub fn close_entry(&mut self) {
        self.touch();
        self.selected_path = None;
        self.active_entry = None;
        self.password_revealed = false;
        self.show_raw = false;
        self.decrypting = false;
    }

    /// passGUI doesn't maximize: whenever the window reports itself maximized (a title-bar
    /// double-click, a maximize button or shortcut the compositor still offers), this says to
    /// restore it, once per maximize, until the window confirms it is restored.
    pub fn should_unmaximize(&mut self, maximized: bool) -> bool {
        if !maximized {
            self.unmaximize_pending = false;
            return false;
        }
        !std::mem::replace(&mut self.unmaximize_pending, true)
    }

    pub fn copy_secret_text(&mut self, tx: &mut Tx, secret: &str, toast_msg: &str) {
        self.touch();
        let secs = self.config.clipboard_clear_secs;
        if secs > 0 {
            let handle = tx.copy_secret(secret, Duration::from_secs(secs));
            self.clipboard_secret = Some((handle, Instant::now(), secs));
            self.set_toast(format!("{toast_msg} (clears in {secs}s)"), false);
        } else {
            tx.copy(secret);
            self.clipboard_secret = None;
            self.set_toast(toast_msg.to_owned(), false);
        }
    }

    pub fn clear_clipboard(&mut self, tx: &mut Tx) {
        self.clipboard_secret = None;
        tx.clear_secret_clipboard();
        tx.copy("");
        self.set_toast("Clipboard cleared", false);
    }

    /// Wipes everything decrypted (open entry, dialogs, copied secret), flushes gpg-agent and
    /// puts the lock screen up when the key needs a typed passphrase.
    /// The open entry, if `path` is it.
    fn open_entry(&self, path: &str) -> Option<&ParsedEntry> {
        self.active_entry
            .as_ref()
            .filter(|_| self.selected_path.as_deref() == Some(path))
    }

    pub fn open_rename_passkey(&mut self) {
        let Some(path) = self.selected_path.clone() else {
            return;
        };
        let Some(pk) = self.open_entry(&path).and_then(|e| e.passkey.as_ref()) else {
            return;
        };
        let name = pk.user_name.clone().unwrap_or_default();
        self.modal = Some(ModalState::RenamePasskey(Box::new(RenamePasskeyModal {
            path,
            name: TextEdit::new(&name),
        })));
    }

    /// Renames the open entry's passkey from the rename dialog: only the name passGUI shows.
    pub fn rename_passkey(&mut self) {
        let Some(ModalState::RenamePasskey(m)) = self.modal.as_ref() else {
            return;
        };
        let path = m.path.clone();
        let name = m.name.text.trim().to_owned();
        let Some(mut entry) = self.open_entry(&path).cloned() else {
            return;
        };
        let Some(pk) = entry.passkey.as_mut() else {
            return;
        };
        pk.user_name = (!name.is_empty()).then_some(name);
        self.request(WorkerRequest::SaveEntry {
            path,
            content: entry.serialize(),
            force: true,
        });
    }

    /// Removes the open entry's passkey: the whole entry if it held nothing else.
    pub fn delete_passkey(&mut self, path: &str) {
        let Some(mut entry) = self.open_entry(path).cloned() else {
            return;
        };
        entry.passkey = None;
        let empty = entry.secret.is_empty()
            && entry.username.is_none()
            && entry.urls.is_empty()
            && entry.totp.is_none()
            && entry.card.is_none()
            && entry.ssh.is_none()
            && entry.identity.is_empty()
            && entry.custom_fields.is_empty()
            && entry.notes.trim().is_empty();
        if empty {
            self.request(WorkerRequest::DeleteEntry {
                path: path.to_owned(),
            });
        } else {
            self.request(WorkerRequest::SaveEntry {
                path: path.to_owned(),
                content: entry.serialize(),
                force: true,
            });
        }
    }

    pub fn lock_vault(&mut self, tx: Option<&mut Tx>) {
        // A passkey request waiting for approval is denied: whoever locked walked away from it.
        self.passkey_prompt = None;
        self.active_entry = None;
        self.password_revealed = false;
        self.show_raw = false;
        self.decrypting = false;
        self.clipboard_secret = None;
        self.modal = None;
        if let Some(tx) = tx {
            tx.clear_secret_clipboard();
        }
        if self.unlock.mode == UnlockMode::Passphrase {
            self.engage_lock();
        }
        self.request(WorkerRequest::LockGpgAgent);
        // The keyring may have gained or lost the passphrase since the last check.
        self.lock_on_check = true;
        self.request(WorkerRequest::CheckUnlock);
    }

    /// Idle time locks the vault while an entry is open or a secret is being typed, or at any
    /// time when there's a lock screen to put up.
    fn auto_lock_armed(&self) -> bool {
        let typing = matches!(
            self.orkestia_dialog(),
            Some(OrkestiaDialog::Editor(e)) if !e.value.text.is_empty()
        );
        self.config.auto_lock_secs > 0
            && (self.active_entry.is_some()
                || typing
                || (self.unlock.mode == UnlockMode::Passphrase && self.lock.is_none()))
    }

    pub fn clipboard_remaining_secs(&self) -> Option<u64> {
        let (_, started, total) = self.clipboard_secret.as_ref()?;
        let elapsed = started.elapsed().as_secs();
        total.checked_sub(elapsed).filter(|&r| r > 0)
    }

    pub fn needs_periodic_tick(&self) -> bool {
        let has_totp = self
            .active_entry
            .as_ref()
            .and_then(|e| e.totp.as_ref())
            .is_some();
        let has_clip = self.clipboard_remaining_secs().is_some();
        let has_toast = self.toast.is_some();
        let has_autolock = self.auto_lock_armed();
        let has_prompt = self.passkey_prompt.is_some();
        let has_daily_update = self.config.update_checks_daily
            && !self.update.package.is_source()
            && self.update.has_key();
        let has_update_install = self.update.status.is_installing();
        has_totp
            || has_clip
            || has_toast
            || has_autolock
            || has_prompt
            || has_daily_update
            || has_update_install
    }

    pub fn tick(&mut self, tx: &mut Tx) -> bool {
        let mut changed = self.expire_passkey_prompt();
        if self.maybe_start_daily_update_check(crate::update::worker::now_unix()) {
            changed = true;
        }
        self.advance_pending_install(Some(tx));
        if let Some(toast) = &self.toast
            && Instant::now() >= toast.expires_at
        {
            self.toast = None;
            changed = true;
        }
        if let Some((_, started, total)) = &self.clipboard_secret
            && started.elapsed().as_secs() >= *total
        {
            self.clipboard_secret = None;
            changed = true;
        }
        if self.auto_lock_armed()
            && self.last_activity.elapsed().as_secs() >= self.config.auto_lock_secs
        {
            self.lock_vault(Some(tx));
            changed = true;
        }
        if self
            .active_entry
            .as_ref()
            .and_then(|e| e.totp.as_ref())
            .is_some()
        {
            changed = true;
        }
        if self.clipboard_secret.is_some() {
            changed = true;
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saving_from_fields_keeps_what_the_editor_does_not_show() {
        let raw = "old-pass\nlogin: alice\nurl: https://a.example\nurl: https://b.example\n\
                   company: Acme\nplan: pro\npasskeyRpId: a.example\npasskeyUserHandle: dQ\n\
                   passkeyCredentialId: Yw\npasskeyAlgorithm: ES256\npasskeyKey: aw\n\
                   notes:\nold note\n";
        let entry = ParsedEntry::parse(raw);
        let mut editor = EditorModal::from_existing("web/a", &entry);
        editor.password = TextEdit::new("new-pass");
        editor.url = TextEdit::new("https://c.example");
        editor.notes = TextEdit::new("new note");

        let saved = ParsedEntry::parse(&editor.build_content());
        assert_eq!(saved.secret.as_str(), "new-pass");
        assert_eq!(saved.username.as_deref(), Some("alice"));
        assert_eq!(saved.urls, vec!["https://c.example", "https://b.example"]);
        assert_eq!(saved.identity, vec![("company".into(), "Acme".into())]);
        assert_eq!(saved.custom_fields, vec![("plan".into(), "pro".into())]);
        assert_eq!(saved.passkey, entry.passkey);
        assert_eq!(saved.notes, "new note");
    }

    #[test]
    fn a_new_entry_from_fields_has_only_what_was_typed() {
        let mut editor = EditorModal::new_entry(None);
        editor.password = TextEdit::new("pw");
        editor.username = TextEdit::new(" bob ");
        editor.totp = TextEdit::new("JBSWY3DPEHPK3PXP");
        assert_eq!(
            editor.build_content().as_str(),
            "pw\nlogin: bob\ntotp: JBSWY3DPEHPK3PXP\n"
        );
    }
}
