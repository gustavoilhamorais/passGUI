use crate::orkestia::{Client, KeyStore, VaultRequest, VaultResponse, handle_vault};
use crate::pass_format::ParsedEntry;
use crate::setup::{self, CreateError, CreatedStore, InstallHint, RemoteReport, StoreInfo, Tools};
use crate::unlock::{self, Passphrase, UnlockError, UnlockStatus};
use crate::update::worker::{UpdateRequest, UpdateResponse, handle_update, handle_update_sync};
use crate::vault::{GitStatus, GrepMatch, PassBackend, VaultEntryMeta};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use zeroize::Zeroizing;

#[derive(Debug)]
pub enum WorkerRequest {
    RefreshVault,
    DecryptEntry {
        path: String,
    },
    QuickCopyPassword {
        path: String,
    },
    SaveEntry {
        path: String,
        content: Zeroizing<String>,
        force: bool,
    },
    RenameEntry {
        old_path: String,
        new_path: String,
    },
    DuplicateEntry {
        src_path: String,
        dst_path: String,
    },
    DeleteEntry {
        path: String,
    },
    DeepSearch {
        query: String,
    },
    GitPull,
    GitPush,
    LockGpgAgent,
    /// Work out how the store's key unlocks ([`unlock::status`]).
    CheckUnlock,
    /// A passphrase typed on the lock screen.
    Unlock {
        status: UnlockStatus,
        passphrase: Passphrase,
    },
    /// Stop the desktop keyring from unlocking the vault ([`unlock::require_passphrase`]).
    RequirePassphrase {
        status: UnlockStatus,
        passphrase: Passphrase,
    },
    /// `request` decrypts: run it only while gpg-agent still has the passphrase for `keygrips`,
    /// else hand it back, so passGUI shows its lock screen instead of gpg popping up a prompt.
    Guarded {
        keygrips: Vec<String>,
        request: Box<WorkerRequest>,
    },
    /// Work on another store from now on, and index it.
    UseStore(PathBuf),
    /// Sign in to a site with a passkey the user approved ([`crate::browser`]).
    PasskeySignIn(Box<crate::browser::work::SignIn>),
    /// Make and store a passkey the user approved.
    PasskeyCreate(Box<crate::browser::work::Creation>),
    /// Send a login's username, password and one-time code to the browser.
    Fill {
        path: String,
        reply: crate::browser::protocol::Reply,
    },
    /// Store imported passkeys where the user confirmed ([`crate::transfer`]).
    ImportPasskeys(Vec<crate::transfer::PlannedImport>),
    /// Write these entries' passkeys to `dest`, unencrypted.
    ExportPasskeys {
        paths: Vec<String>,
        dest: PathBuf,
        account_seed: String,
    },
    /// Decrypt every entry once to rebuild the site index.
    RebuildIndex {
        paths: Vec<String>,
    },
    /// The onboarding's work ([`crate::setup`]).
    Setup(SetupRequest),
    /// Anything about the Orkestia Vault ([`crate::orkestia`]). It runs on a thread of its own.
    Vault(VaultRequest),
    /// Automatic update network work ([`crate::update`]). Runs on a third thread and doesn't
    /// count toward vault requests in flight.
    Update(UpdateRequest),
}

#[derive(Debug)]
pub enum SetupRequest {
    /// Which tools are installed, how to install `pass`, and the stores already on disk.
    Probe,
    /// What a folder holds, as a store.
    Inspect(PathBuf),
    TestRemote {
        url: String,
    },
    Clone {
        url: String,
        dest: PathBuf,
    },
    Create {
        email: String,
        passphrase: Passphrase,
        dest: PathBuf,
        reuse_existing: bool,
    },
    GitInit {
        store: PathBuf,
        email: Option<String>,
    },
}

#[derive(Debug)]
pub enum SetupResponse {
    Probed {
        tools: Tools,
        install: InstallHint,
        stores: Vec<StoreInfo>,
    },
    Inspected(StoreInfo),
    RemoteTested(RemoteReport),
    Cloned {
        report: RemoteReport,
        result: Result<StoreInfo, String>,
    },
    Created(Result<CreatedStore, CreateError>),
    GitInitialized(Result<StoreInfo, String>),
}

#[derive(Debug)]
pub enum WorkerResponse {
    VaultRefreshed {
        entries: Result<Vec<VaultEntryMeta>, String>,
        git: GitStatus,
    },
    EntryDecrypted {
        path: String,
        result: Result<Box<ParsedEntry>, String>,
    },
    QuickCopyReady {
        path: String,
        secret: Result<Zeroizing<String>, String>,
    },
    EntrySaved {
        path: String,
        result: Result<(), String>,
    },
    EntryRenamed {
        old_path: String,
        new_path: String,
        result: Result<(), String>,
    },
    EntryDuplicated {
        dst_path: String,
        result: Result<(), String>,
    },
    EntryDeleted {
        path: String,
        result: Result<(), String>,
    },
    DeepSearchDone {
        query: String,
        result: Result<Vec<GrepMatch>, String>,
    },
    GitSyncDone {
        op: &'static str,
        result: Result<String, String>,
        git: GitStatus,
    },
    GpgLocked {
        result: Result<(), String>,
    },
    UnlockChecked(UnlockStatus),
    Unlocked {
        result: Result<(), UnlockError>,
    },
    PassphraseRequired {
        /// Checked again after the change.
        status: UnlockStatus,
        result: Result<(), UnlockError>,
    },
    /// gpg-agent has forgotten the passphrase: `retry` runs once the lock screen opens.
    PassphraseNeeded {
        retry: Box<WorkerRequest>,
    },
    /// A browser request touched an entry; the browser has its answer already.
    Browser(crate::browser::work::Outcome),
    PasskeysImported(crate::transfer::ImportReport),
    PasskeysExported(crate::transfer::ExportReport),
    IndexRebuilt(crate::transfer::RebuildReport),
    /// [`WorkerRequest::UseStore`]: the new store, indexed.
    StoreSwitched {
        entries: Result<Vec<VaultEntryMeta>, String>,
        git: GitStatus,
    },
    Setup(SetupResponse),
    Vault(VaultResponse),
    Update(UpdateResponse),
}

/// What the worker works on: the pass store, and the Orkestia Vault while one is open.
pub struct Backends {
    pub pass: PassBackend,
    pub vault: Option<Client>,
    /// Where Orkestia API keys are kept.
    pub keys: KeyStore,
}

impl Backends {
    pub fn new(pass: PassBackend, keys: KeyStore) -> Self {
        Self {
            pass,
            vault: None,
            keys,
        }
    }
}

pub struct VaultWorker {
    pass: Sender<WorkerRequest>,
    orkestia: Sender<VaultRequest>,
    update: Sender<UpdateRequest>,
    rx: Receiver<WorkerResponse>,
    /// Requests in flight on the pass and Orkestia lanes (update messages never count).
    in_flight: AtomicUsize,
}

impl VaultWorker {
    /// The pass store, Orkestia Vault and updater each get a thread: a slow network or download
    /// never holds up pass.
    pub fn spawn(backends: Backends, wake: impl Fn() + Send + Clone + 'static) -> Self {
        let (pass_tx, pass_rx) = mpsc::channel::<WorkerRequest>();
        let (orkestia_tx, orkestia_rx) = mpsc::channel::<VaultRequest>();
        let (update_tx, update_rx) = mpsc::channel::<UpdateRequest>();
        let (resp_tx, resp_rx) = mpsc::channel::<WorkerResponse>();
        let Backends {
            pass: mut store,
            mut vault,
            keys,
        } = backends;

        let answers = resp_tx.clone();
        let woke = wake.clone();
        thread::Builder::new()
            .name("passgui-vault-worker".into())
            .spawn(move || {
                while let Ok(req) = pass_rx.recv() {
                    if answers.send(handle_pass(&mut store, req)).is_err() {
                        break;
                    }
                    woke();
                }
            })
            .expect("spawn vault worker thread");
        let ork_answers = resp_tx.clone();
        let ork_wake = wake.clone();
        thread::Builder::new()
            .name("passgui-orkestia-worker".into())
            .spawn(move || {
                while let Ok(req) = orkestia_rx.recv() {
                    let resp = WorkerResponse::Vault(handle_vault(&keys, &mut vault, req));
                    if ork_answers.send(resp).is_err() {
                        break;
                    }
                    ork_wake();
                }
            })
            .expect("spawn orkestia worker thread");
        thread::Builder::new()
            .name("passgui-update-worker".into())
            .spawn(move || {
                while let Ok(req) = update_rx.recv() {
                    let mut closed = false;
                    handle_update(req, |resp| {
                        if !closed {
                            if resp_tx.send(WorkerResponse::Update(resp)).is_err() {
                                closed = true;
                            } else {
                                wake();
                            }
                        }
                    });
                    if closed {
                        break;
                    }
                }
            })
            .expect("spawn update worker thread");

        Self {
            pass: pass_tx,
            orkestia: orkestia_tx,
            update: update_tx,
            rx: resp_rx,
            in_flight: AtomicUsize::new(0),
        }
    }

    pub fn send(&self, req: WorkerRequest) {
        match req {
            WorkerRequest::Update(req) => drop(self.update.send(req)),
            WorkerRequest::Vault(req) => {
                self.in_flight.fetch_add(1, Ordering::SeqCst);
                if self.orkestia.send(req).is_err() {
                    self.in_flight.fetch_sub(1, Ordering::SeqCst);
                }
            }
            req => {
                self.in_flight.fetch_add(1, Ordering::SeqCst);
                if self.pass.send(req).is_err() {
                    self.in_flight.fetch_sub(1, Ordering::SeqCst);
                }
            }
        }
    }

    pub fn drain(&self) -> Vec<WorkerResponse> {
        let mut out = Vec::new();
        while let Ok(r) = self.rx.try_recv() {
            if !matches!(r, WorkerResponse::Update(_)) {
                let _ = self
                    .in_flight
                    .try_update(Ordering::SeqCst, Ordering::SeqCst, |v| {
                        Some(v.saturating_sub(1))
                    });
            }
            out.push(r);
        }
        out
    }

    /// Number of pass and Orkestia requests sent and not yet drained.
    pub fn in_flight(&self) -> usize {
        self.in_flight.load(Ordering::SeqCst)
    }
}

/// Runs one request here and now, for callers without a worker.
pub fn handle_request(backends: &mut Backends, req: WorkerRequest) -> WorkerResponse {
    match req {
        WorkerRequest::Update(req) => WorkerResponse::Update(handle_update_sync(req)),
        WorkerRequest::Vault(req) => {
            WorkerResponse::Vault(handle_vault(&backends.keys, &mut backends.vault, req))
        }
        req => handle_pass(&mut backends.pass, req),
    }
}

/// Runs one request against the pass store, which [`WorkerRequest::UseStore`] replaces.
pub fn handle_pass(backend: &mut PassBackend, req: WorkerRequest) -> WorkerResponse {
    match req {
        WorkerRequest::UseStore(dir) => {
            *backend = backend.with_store(dir);
            WorkerResponse::StoreSwitched {
                entries: backend.list_entries(),
                git: backend.git_status(),
            }
        }
        WorkerRequest::Setup(req) => WorkerResponse::Setup(handle_setup(backend, req)),
        WorkerRequest::PasskeySignIn(req) => crate::browser::work::sign_in(backend, *req),
        WorkerRequest::PasskeyCreate(req) => crate::browser::work::create(backend, *req),
        WorkerRequest::Fill { path, reply } => crate::browser::work::fill(backend, path, reply),
        WorkerRequest::ImportPasskeys(items) => crate::transfer::import(backend, items),
        WorkerRequest::ExportPasskeys {
            paths,
            dest,
            account_seed,
        } => crate::transfer::export(backend, paths, dest, &account_seed),
        WorkerRequest::RebuildIndex { paths } => crate::transfer::rebuild_index(backend, paths),
        WorkerRequest::RefreshVault => WorkerResponse::VaultRefreshed {
            entries: backend.list_entries(),
            git: backend.git_status(),
        },
        WorkerRequest::DecryptEntry { path } => {
            let result = backend
                .show(&path)
                .map(|raw| Box::new(ParsedEntry::parse(&raw)));
            WorkerResponse::EntryDecrypted { path, result }
        }
        WorkerRequest::QuickCopyPassword { path } => {
            let secret = backend.show(&path).map(|raw| {
                let first = raw.lines().next().unwrap_or_default().to_owned();
                Zeroizing::new(first)
            });
            WorkerResponse::QuickCopyReady { path, secret }
        }
        WorkerRequest::SaveEntry {
            path,
            content,
            force,
        } => {
            let result = backend.insert_multiline(&path, &content, force);
            WorkerResponse::EntrySaved { path, result }
        }
        WorkerRequest::RenameEntry { old_path, new_path } => {
            let result = backend.move_entry(&old_path, &new_path);
            WorkerResponse::EntryRenamed {
                old_path,
                new_path,
                result,
            }
        }
        WorkerRequest::DuplicateEntry { src_path, dst_path } => {
            let result = backend.copy_entry(&src_path, &dst_path);
            WorkerResponse::EntryDuplicated { dst_path, result }
        }
        WorkerRequest::DeleteEntry { path } => {
            let result = backend.remove_entry(&path);
            WorkerResponse::EntryDeleted { path, result }
        }
        WorkerRequest::DeepSearch { query } => {
            let result = backend.grep(&query);
            WorkerResponse::DeepSearchDone { query, result }
        }
        WorkerRequest::GitPull => {
            let result = backend.git_pull();
            let git = backend.git_status();
            WorkerResponse::GitSyncDone {
                op: "pull",
                result,
                git,
            }
        }
        WorkerRequest::GitPush => {
            let result = backend.git_push();
            let git = backend.git_status();
            WorkerResponse::GitSyncDone {
                op: "push",
                result,
                git,
            }
        }
        WorkerRequest::LockGpgAgent => WorkerResponse::GpgLocked {
            result: backend.lock_gpg_agent(),
        },
        WorkerRequest::CheckUnlock => WorkerResponse::UnlockChecked(unlock::status(backend)),
        WorkerRequest::Unlock { status, passphrase } => WorkerResponse::Unlocked {
            result: unlock::verify(backend, &status, &passphrase),
        },
        WorkerRequest::RequirePassphrase { status, passphrase } => {
            let result = unlock::require_passphrase(backend, &status, &passphrase);
            WorkerResponse::PassphraseRequired {
                status: unlock::status(backend),
                result,
            }
        }
        WorkerRequest::Guarded { keygrips, request } => {
            if unlock::is_cached(backend, &keygrips) {
                handle_pass(backend, *request)
            } else {
                WorkerResponse::PassphraseNeeded { retry: request }
            }
        }
        // Routed to the Orkestia Vault or updater before the store sees it.
        WorkerRequest::Vault(_) | WorkerRequest::Update(_) => WorkerResponse::VaultRefreshed {
            entries: backend.list_entries(),
            git: backend.git_status(),
        },
    }
}

fn handle_setup(backend: &PassBackend, req: SetupRequest) -> SetupResponse {
    match req {
        SetupRequest::Probe => SetupResponse::Probed {
            tools: Tools::find(),
            install: setup::install_hint(&setup::read_os_release()),
            stores: setup::find_local_stores(backend),
        },
        SetupRequest::Inspect(path) => {
            SetupResponse::Inspected(setup::inspect_store(backend, &path))
        }
        SetupRequest::TestRemote { url } => SetupResponse::RemoteTested(setup::test_remote(&url)),
        SetupRequest::Clone { url, dest } => {
            let (report, result) = setup::clone_store(backend, &url, &dest);
            SetupResponse::Cloned { report, result }
        }
        SetupRequest::Create {
            email,
            passphrase,
            dest,
            reuse_existing,
        } => SetupResponse::Created(setup::create_store(
            backend,
            &email,
            &passphrase,
            &dest,
            reuse_existing,
        )),
        SetupRequest::GitInit { store, email } => SetupResponse::GitInitialized(
            setup::git_init(backend, &store, email.as_deref())
                .map(|()| setup::inspect_store(backend, &store)),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn in_flight_counter_tracks_pass_requests_and_returns_to_zero() {
        let dir = tempfile::tempdir().unwrap();
        let backend = PassBackend::new(dir.path().to_path_buf(), None);
        let worker = VaultWorker::spawn(Backends::new(backend, KeyStore::memory()), || {});
        assert_eq!(worker.in_flight(), 0);

        worker.send(WorkerRequest::RefreshVault);
        worker.send(WorkerRequest::RefreshVault);
        assert!(worker.in_flight() <= 2);

        let deadline = Instant::now() + Duration::from_secs(5);
        let mut drained = 0usize;
        while drained < 2 && Instant::now() < deadline {
            drained += worker.drain().len();
            if drained < 2 {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        assert_eq!(drained, 2);
        assert_eq!(
            worker.in_flight(),
            0,
            "in_flight counter must return to zero after draining"
        );
    }
}
