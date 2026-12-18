//! The onboarding's state and what its buttons do: pick a vault on this computer, clone one over
//! SSH, or start a new one; offer `pass git`; or first, say how to install `pass`. The work runs
//! on the vault worker ([`crate::setup`]); [`crate::ui::onboarding`] draws it.

use crate::app_state::AppState;
use crate::setup::{self, CreateError, InstallHint, RemoteReport, StoreInfo, Tools};
use crate::unlock::Passphrase;
use crate::vault::PassBackend;
use crate::worker::{SetupRequest, SetupResponse, WorkerRequest};
use rune::{TextEdit, Tx};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// `pass` isn't installed: how to install it.
    Install,
    /// The three ways in.
    Welcome,
    Local,
    Remote,
    Create,
    /// Connect an Orkestia Vault instead of a pass store ([`crate::orkestia`]).
    Orkestia,
    /// Offer `pass git init` (a store without git).
    Git,
    Done,
}

impl Step {
    /// Its place on the onboarding's four-stop progress line.
    pub fn stage(self) -> usize {
        match self {
            Step::Install | Step::Welcome => 0,
            Step::Local | Step::Remote | Step::Create | Step::Orkestia => 1,
            Step::Git => 2,
            Step::Done => 3,
        }
    }
}

/// Where the vault being set up came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Local,
    Remote,
    Created,
}

pub struct Onboarding {
    pub step: Step,
    /// The first probe has answered.
    pub probed: bool,
    pub tools: Tools,
    pub install: InstallHint,
    /// Initialized stores already on this computer.
    pub found: Vec<StoreInfo>,
    pub local_path: TextEdit,
    pub remote_url: TextEdit,
    pub remote_dest: TextEdit,
    pub email: TextEdit,
    pub passphrase: TextEdit,
    pub confirm: TextEdit,
    /// Where "Start a new vault" puts the store.
    pub new_dest: PathBuf,
    /// The last connection test or clone.
    pub remote: Option<RemoteReport>,
    /// Work in flight, said on the busy button.
    pub busy: Option<&'static str>,
    pub error: Option<String>,
    /// A secret key for the typed e-mail already exists (its fingerprint): offer to reuse it.
    pub existing_key: Option<String>,
    /// The vault set up so far.
    pub store: Option<StoreInfo>,
    pub origin: Option<Origin>,
    /// The key a new vault is encrypted to.
    pub fingerprint: Option<String>,
    /// Errors so far: each one replays the error's shake.
    pub failures: u32,
    /// Opened from Settings over a working vault: closing it goes back to that vault.
    pub over_vault: bool,
}

impl Onboarding {
    pub fn new(over_vault: bool) -> Self {
        let free = setup::free_store_dir();
        Self {
            step: Step::Welcome,
            probed: false,
            tools: Tools {
                pass: true,
                gpg: true,
                git: true,
            },
            install: InstallHint {
                distro: "Linux".into(),
                command: None,
            },
            found: Vec::new(),
            local_path: TextEdit::new(setup::tilde(&setup::default_store_dir())),
            remote_url: TextEdit::new(""),
            remote_dest: TextEdit::new(setup::tilde(&free)),
            email: TextEdit::new(""),
            passphrase: TextEdit::new("").secure(),
            confirm: TextEdit::new("").secure(),
            new_dest: free,
            remote: None,
            busy: None,
            error: None,
            existing_key: None,
            store: None,
            origin: None,
            fingerprint: None,
            failures: 0,
            over_vault,
        }
    }

    fn fail(&mut self, message: impl Into<String>) {
        self.busy = None;
        self.error = Some(message.into());
        self.failures += 1;
    }

    /// The typed passphrases differ (the confirmation is only checked once typed into).
    pub fn passphrase_mismatch(&self) -> bool {
        self.passphrase.text != self.confirm.text
    }
}

/// The store needs setting up before passGUI can show it: `pass` is missing, or the store has
/// no `.gpg-id`.
pub fn needed(backend: &PassBackend) -> bool {
    !setup::on_path("pass") || !backend.store_dir().join(".gpg-id").is_file()
}

impl AppState {
    /// Puts the onboarding up and has the worker look around. `over_vault` when a vault is
    /// already open (from Settings).
    pub fn open_onboarding(&mut self, over_vault: bool) {
        self.modal = None;
        self.sidebar_open = false;
        let mut ob = Onboarding::new(over_vault);
        ob.busy = Some("Looking around…");
        self.onboarding = Some(Box::new(ob));
        self.request(WorkerRequest::Setup(SetupRequest::Probe));
    }

    /// No pass store where passGUI looks: the folder is missing or has no `.gpg-id`.
    pub fn store_missing(&self) -> bool {
        self.store_dir
            .as_deref()
            .is_none_or(|d| !d.join(".gpg-id").is_file())
    }

    /// The close button: back to the vault (or the empty window, if there's none yet).
    pub fn close_onboarding(&mut self) {
        self.onboarding = None;
    }

    pub fn onboarding_go(&mut self, step: Step) {
        if let Some(ob) = self.onboarding.as_deref_mut() {
            ob.step = step;
            ob.error = None;
            ob.existing_key = None;
            ob.busy = None;
        }
    }

    pub fn onboarding_back(&mut self) {
        let Some(ob) = self.onboarding.as_deref() else {
            return;
        };
        let back = match ob.step {
            Step::Local | Step::Remote | Step::Create | Step::Orkestia => Step::Welcome,
            other => other,
        };
        self.onboarding_go(back);
    }

    /// "Check again" on the install step.
    pub fn onboarding_recheck(&mut self) {
        let Some(ob) = self.onboarding.as_deref_mut() else {
            return;
        };
        if ob.busy.is_some() {
            return;
        }
        ob.busy = Some("Checking…");
        ob.error = None;
        self.request(WorkerRequest::Setup(SetupRequest::Probe));
    }

    /// A found vault's card: fills the path in.
    pub fn onboarding_pick_found(&mut self, path: PathBuf) {
        if let Some(ob) = self.onboarding.as_deref_mut() {
            ob.local_path = TextEdit::new(setup::tilde(&path));
            ob.error = None;
        }
    }

    /// "Use this vault".
    pub fn onboarding_use_local(&mut self) {
        let Some(ob) = self.onboarding.as_deref_mut() else {
            return;
        };
        if ob.busy.is_some() {
            return;
        }
        let typed = ob.local_path.text.trim().to_owned();
        if typed.is_empty() {
            return ob.fail("Type the folder your vault is in.");
        }
        ob.busy = Some("Opening…");
        ob.error = None;
        let path = setup::expand_home(&typed);
        self.request(WorkerRequest::Setup(SetupRequest::Inspect(path)));
    }

    /// "Test connection".
    pub fn onboarding_test_remote(&mut self) {
        let Some(ob) = self.onboarding.as_deref_mut() else {
            return;
        };
        if ob.busy.is_some() {
            return;
        }
        let url = ob.remote_url.text.trim().to_owned();
        if url.is_empty() {
            return ob.fail("Paste the address of your vault's git repository.");
        }
        ob.busy = Some("Connecting…");
        ob.error = None;
        ob.remote = None;
        self.request(WorkerRequest::Setup(SetupRequest::TestRemote { url }));
    }

    /// "Clone vault".
    pub fn onboarding_clone(&mut self) {
        let Some(ob) = self.onboarding.as_deref_mut() else {
            return;
        };
        if ob.busy.is_some() {
            return;
        }
        let url = ob.remote_url.text.trim().to_owned();
        let dest = ob.remote_dest.text.trim().to_owned();
        if url.is_empty() {
            return ob.fail("Paste the address of your vault's git repository.");
        }
        if dest.is_empty() {
            return ob.fail("Choose a folder to clone the vault into.");
        }
        if !ob.tools.git {
            return ob.fail("Cloning needs git, which isn't installed.");
        }
        ob.busy = Some("Cloning…");
        ob.error = None;
        let dest = setup::expand_home(&dest);
        self.request(WorkerRequest::Setup(SetupRequest::Clone { url, dest }));
    }

    /// "Create vault" (`reuse_existing`: "Use that key", after one turned up for the e-mail).
    pub fn onboarding_create(&mut self, reuse_existing: bool) {
        let Some(ob) = self.onboarding.as_deref_mut() else {
            return;
        };
        if ob.busy.is_some() {
            return;
        }
        let email = ob.email.text.trim().to_owned();
        if !setup::valid_email(&email) {
            return ob.fail("Type the e-mail address your key will carry, like you@example.org.");
        }
        if !reuse_existing && ob.passphrase_mismatch() {
            return ob.fail("The passphrases don't match.");
        }
        ob.busy = Some(if reuse_existing {
            "Creating your vault…"
        } else {
            "Creating your key…"
        });
        ob.error = None;
        let passphrase = Passphrase::new(&ob.passphrase.text);
        let dest = ob.new_dest.clone();
        self.request(WorkerRequest::Setup(SetupRequest::Create {
            email,
            passphrase,
            dest,
            reuse_existing,
        }));
    }

    /// The git step's two buttons.
    pub fn onboarding_git(&mut self, enable: bool) {
        let Some(ob) = self.onboarding.as_deref_mut() else {
            return;
        };
        if ob.busy.is_some() {
            return;
        }
        if !enable {
            return self.onboarding_go(Step::Done);
        }
        let Some(store) = ob.store.as_ref().map(|s| s.path.clone()) else {
            return;
        };
        if !ob.tools.git {
            return ob.fail("git isn't installed. Install it, or skip this for now.");
        }
        let email = (ob.origin == Some(Origin::Created))
            .then(|| ob.email.text.trim().to_owned())
            .filter(|e| !e.is_empty());
        ob.busy = Some("Turning on git…");
        ob.error = None;
        self.request(WorkerRequest::Setup(SetupRequest::GitInit { store, email }));
    }

    /// "Open vault" on the last step: passGUI switches to the new vault and remembers it.
    pub fn onboarding_finish(&mut self) {
        let Some(ob) = self.onboarding.take() else {
            return;
        };
        let Some(store) = ob.store else {
            self.onboarding = Some(ob);
            return;
        };
        self.config.store_dir = Some(store.path.display().to_string());
        self.save_config();
        // A vault that already held entries opens behind the lock screen, as at launch; a new
        // one is empty, and its passphrase was typed a moment ago.
        self.switch_store(store.path, ob.origin != Some(Origin::Created));
        self.set_toast("Your vault is open", false);
    }

    /// Points passGUI at another store: forgets everything of the current one and indexes the new.
    pub fn switch_store(&mut self, dir: PathBuf, lock_after: bool) {
        self.store_dir_display = dir.display().to_string();
        self.store_dir = Some(dir.clone());
        self.pass_dir = Some(dir.clone());
        self.vault_kind = crate::config::VaultKind::Pass;
        self.config.vault = crate::config::VaultKind::Pass;
        self.orkestia.close_vault();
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
        self.lock_on_check = lock_after;
        self.request(WorkerRequest::UseStore(dir));
        self.request(WorkerRequest::CheckUnlock);
    }

    pub(crate) fn apply_setup(&mut self, resp: SetupResponse, tx: Option<&mut Tx>) {
        let Some(ob) = self.onboarding.as_deref_mut() else {
            return;
        };
        match resp {
            SetupResponse::Probed {
                tools,
                install,
                stores,
            } => {
                let first = !ob.probed;
                ob.probed = true;
                ob.busy = None;
                ob.tools = tools;
                ob.install = install;
                if first && let Some(found) = stores.first() {
                    ob.local_path = TextEdit::new(setup::tilde(&found.path));
                }
                ob.found = stores;
                if !tools.pass {
                    ob.step = Step::Install;
                    if !first {
                        ob.fail("pass still isn't installed.");
                    }
                } else if ob.step == Step::Install {
                    ob.step = Step::Welcome;
                    ob.error = None;
                }
            }
            SetupResponse::Inspected(info) => {
                ob.busy = None;
                let shown = setup::tilde(&info.path);
                if !info.exists {
                    ob.fail(format!("There's no folder at {shown}."));
                } else if !info.initialized {
                    ob.fail(format!(
                        "{shown} isn't a pass vault: it has no .gpg-id. Start a new vault instead?"
                    ));
                } else {
                    ob.step = if info.git { Step::Done } else { Step::Git };
                    ob.origin = Some(Origin::Local);
                    ob.store = Some(info);
                }
            }
            SetupResponse::RemoteTested(report) => {
                ob.busy = None;
                if let Err(e) = &report.result {
                    let e = e.clone();
                    ob.fail(e);
                }
                ob.remote = Some(report);
            }
            SetupResponse::Cloned { report, result } => {
                ob.busy = None;
                // A clone refused before connecting has no report worth showing.
                if report.target.is_some() || report.kex.is_some() {
                    ob.remote = Some(report);
                }
                match result {
                    Ok(info) => {
                        ob.origin = Some(Origin::Remote);
                        ob.store = Some(info);
                        ob.step = Step::Done;
                    }
                    Err(e) => ob.fail(e),
                }
            }
            SetupResponse::Created(result) => {
                ob.busy = None;
                match result {
                    Ok(created) => {
                        ob.passphrase = TextEdit::new("").secure();
                        ob.confirm = TextEdit::new("").secure();
                        ob.origin = Some(Origin::Created);
                        ob.fingerprint = Some(created.fingerprint);
                        ob.step = if created.store.git {
                            Step::Done
                        } else {
                            Step::Git
                        };
                        ob.store = Some(created.store);
                    }
                    Err(CreateError::KeyExists(fpr)) => {
                        ob.existing_key = Some(fpr);
                        ob.fail("This computer already has a key for that e-mail.");
                    }
                    Err(CreateError::Failed(e)) => ob.fail(e),
                }
            }
            SetupResponse::GitInitialized(result) => {
                ob.busy = None;
                match result {
                    Ok(info) => {
                        ob.store = Some(info);
                        ob.step = Step::Done;
                    }
                    Err(e) => ob.fail(e),
                }
            }
        }
        if let Some(tx) = tx {
            // A worker answer, not input, changed the step or raised an error: animate it.
            tx.animated();
        }
    }
}
