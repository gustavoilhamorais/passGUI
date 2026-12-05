use crate::config::{AppConfig, ThemeMode};
use crate::generator::{
    PassphraseOptions, PasswordOptions, generate_passphrase, generate_password,
};
use crate::pass_format::ParsedEntry;
use crate::unlock::{Passphrase, UnlockError, UnlockMode, UnlockStatus};
use crate::vault::{
    FolderCount, GitStatus, GrepMatch, PassBackend, SortMode, VaultEntryMeta, build_folder_tree,
    filter_and_sort_entries,
};
use crate::worker::{VaultWorker, WorkerRequest, WorkerResponse};
use rune::{SecretCopy, TextEdit, Tx};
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
        let mut lines = vec![self.password.text.clone()];
        let user = self.username.text.trim();
        if !user.is_empty() {
            lines.push(format!("login: {user}"));
        }
        let url = self.url.text.trim();
        if !url.is_empty() {
            lines.push(format!("url: {url}"));
        }
        let totp = self.totp.text.trim();
        if !totp.is_empty() {
            if totp.starts_with("otpauth://") {
                lines.push(totp.to_owned());
            } else {
                lines.push(format!("totp: {totp}"));
            }
        }
        let notes = self.notes.text.trim_end_matches('\n');
        if !notes.trim().is_empty() {
            lines.push("notes:".to_owned());
            lines.push(notes.to_owned());
        }
        let mut out = lines.join("\n");
        out.push('\n');
        Zeroizing::new(out)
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
    ConfirmDelete { path: String },
    Rename(Box<RenameModal>),
    Settings,
    Keyring(Box<KeyringModal>),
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
    pub sync_backend: Option<PassBackend>,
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
}

impl AppState {
    pub fn new(backend: PassBackend, worker: Option<VaultWorker>) -> Self {
        let store_dir_display = backend.store_dir().display().to_string();
        let backend_for_check = backend.clone();
        let config = AppConfig::load();
        let sync_backend = if worker.is_none() {
            Some(backend)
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
            splash: false,
            splash_t0: None,
            unlock: UnlockStatus::default(),
            lock: None,
            lock_on_check: true,
            wants_window: false,
            sidebar_open: false,
            unmaximize_pending: false,
            onboarding: None,
        };
        let needs_setup = crate::onboarding::needed(&backend_for_check);
        state.request(WorkerRequest::RefreshVault);
        state.request(WorkerRequest::CheckUnlock);
        if needs_setup {
            state.open_onboarding(false);
        }
        state
    }

    /// Synthetic demo vault for deterministic headless visual snapshots (zero real user data).
    pub fn demo(dark: bool) -> Self {
        let config = AppConfig {
            theme: if dark { ThemeMode::Dark } else { ThemeMode::Light },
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
            },
            modal: None,
            toast: None,
            clipboard_secret: None,
            last_activity: Instant::now(),
            list_scroll_start: 0,
            focus_search_pending: false,
            worker: None,
            sync_backend: None,
            splash: false,
            splash_t0: None,
            unlock: UnlockStatus::default(),
            lock: None,
            lock_on_check: false,
            wants_window: false,
            sidebar_open: false,
            unmaximize_pending: false,
            onboarding: None,
        }
    }

    pub fn is_dark(&self, system_dark: bool) -> bool {
        match self.config.theme {
            ThemeMode::System => system_dark,
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
        }
    }

    pub fn dismiss_splash(&mut self) {
        self.splash = false;
        self.splash_t0 = None;
    }

    pub fn touch(&mut self) {
        self.last_activity = Instant::now();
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

    /// Puts the lock screen up (or keeps the one that's up), hiding everything decrypted.
    fn engage_lock(&mut self) {
        self.modal = None;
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
        true
    }

    pub fn apply_response(&mut self, resp: WorkerResponse, tx: Option<&mut Tx>) {
        match resp {
            WorkerResponse::VaultRefreshed { entries, git } => {
                self.git_status = git;
                match entries {
                    Ok(list) => {
                        self.entries = list;
                        self.folders = build_folder_tree(&self.entries);
                        self.rebuild_filter();
                    }
                    Err(e) => self.set_toast(format!("Failed to index vault: {e}"), true),
                }
            }
            WorkerResponse::EntryDecrypted { path, result } => {
                if self.selected_path.as_deref() == Some(path.as_str()) {
                    self.decrypting = false;
                    match result {
                        Ok(parsed) => {
                            self.active_entry = Some(*parsed);
                            self.password_revealed = false;
                            self.show_raw = false;
                            self.config.record_recent(&path);
                            let _ = self.config.save();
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
                        self.copy_secret_text(tx, sec.as_str(), &format!("Copied password for {path}"));
                    }
                    self.config.record_recent(&path);
                    let _ = self.config.save();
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
                    if self.selected_path.as_deref() == Some(path.as_str()) {
                        self.selected_path = None;
                        self.active_entry = None;
                    }
                    self.set_toast(format!("Deleted {path}"), false);
                    self.request(WorkerRequest::RefreshVault);
                }
                Err(e) => self.set_toast(format!("Delete failed: {e}"), true),
            },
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
            WorkerResponse::GpgLocked { result } => match (result, self.unlock.mode) {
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
            },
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
            WorkerResponse::PassphraseNeeded { retry } => {
                self.engage_lock();
                if let Some(lock) = self.lock.as_mut() {
                    lock.pending = Some(retry);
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
    pub fn lock_vault(&mut self, tx: Option<&mut Tx>) {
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

    /// Idle time locks the vault while an entry is open, or at any time when there's a lock
    /// screen to put up.
    fn auto_lock_armed(&self) -> bool {
        self.config.auto_lock_secs > 0
            && (self.active_entry.is_some()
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
        has_totp || has_clip || has_toast || has_autolock
    }

    pub fn tick(&mut self, tx: &mut Tx) -> bool {
        let mut changed = false;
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
