#![forbid(unsafe_code)]

//! The onboarding, end to end: the real `gpg`, `pass` and `git` against throwaway GnuPG homes
//! and stores, driven through the headless UI.

use passgui::app_state::{AppState, ModalState};
use passgui::config::AppConfig;
use passgui::onboarding::{Onboarding, Origin, Step};
use passgui::setup::{InstallHint, StoreInfo, Tools};
use passgui::ui::{MIN_WINDOW, view};
use passgui::unlock::UnlockMode;
use passgui::vault::PassBackend;
use passgui::worker::{SetupResponse, WorkerResponse};
use rune::{Env, Key, Runtime, TextEdit};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use tempfile::TempDir;

/// A GnuPG home (no keys yet) and a store path that doesn't exist yet, in one temp dir.
struct Sandbox {
    root: TempDir,
    gnupg: PathBuf,
}

impl Sandbox {
    fn new() -> Self {
        let root = TempDir::new().expect("tempdir");
        let gnupg = root.path().join("gnupg");
        std::fs::create_dir_all(&gnupg).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&gnupg, std::fs::Permissions::from_mode(0o700)).unwrap();
        Self { root, gnupg }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.path().join(name)
    }

    fn backend(&self, store: &str) -> PassBackend {
        PassBackend::new(self.path(store), Some(self.gnupg.clone()))
    }

    /// A key for `email` without a passphrase, made outside passGUI.
    fn add_key(&self, email: &str) {
        let batch = format!(
            "Key-Type: RSA\nKey-Length: 2048\nName-Email: {email}\nExpire-Date: 0\n%no-protection\n%commit\n"
        );
        let mut child = Command::new("gpg")
            .env("GNUPGHOME", &self.gnupg)
            .args(["--batch", "--gen-key"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(batch.as_bytes())
            .unwrap();
        assert!(child.wait().unwrap().success());
    }

    /// An initialized store at `name` with one entry, encrypted to `email`'s key.
    fn add_store(&self, name: &str, email: &str) -> PathBuf {
        let store = self.path(name);
        self.pass(&store, &["init", email]);
        let backend = PassBackend::new(store.clone(), Some(self.gnupg.clone()));
        backend
            .insert_multiline("work/acme", "S3cret!\nlogin: alice\n", false)
            .unwrap();
        store
    }

    fn pass(&self, store: &Path, args: &[&str]) {
        let out = Command::new("pass")
            .env("GNUPGHOME", &self.gnupg)
            .env("PASSWORD_STORE_DIR", store)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "pass {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A tall window, so every step's blocks are on screen without scrolling.
fn runtime(state: AppState) -> Runtime<AppState> {
    runtime_sized(state, (1160.0, 980.0))
}

fn runtime_sized(state: AppState, size: (f32, f32)) -> Runtime<AppState> {
    let env = Env {
        system_dark: true,
        scale: 1.0,
    };
    let mut rt = Runtime::new(state, view, size, env);
    rt.frame(0.0);
    rt.frame(2.0);
    rt
}

fn tap(rt: &mut Runtime<AppState>, key: &str) {
    rt.frame(0.0);
    let (x, y) = rt
        .find(key)
        .unwrap_or_else(|| panic!("'{key}' not found in the view"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
    // Let the step's blocks rise in, so the next tap finds them where they rest.
    rt.frame(2.0);
}

fn type_into(rt: &mut Runtime<AppState>, key: &str, text: &str) {
    tap(rt, key);
    rt.key(Key::Text(text.to_owned()).into());
    rt.frame(1.0 / 60.0);
}

fn ob(rt: &Runtime<AppState>) -> &Onboarding {
    rt.state
        .onboarding
        .as_deref()
        .expect("the onboarding is up")
}

fn ob_mut(rt: &mut Runtime<AppState>) -> &mut Onboarding {
    rt.state
        .onboarding
        .as_deref_mut()
        .expect("the onboarding is up")
}

fn error(rt: &Runtime<AppState>) -> String {
    ob(rt).error.clone().unwrap_or_default()
}

/// A store without `.gpg-id` opens the onboarding over the window, with nothing of a vault
/// behind it; Escape closes it.
#[test]
fn an_uninitialized_store_opens_the_onboarding() {
    let sb = Sandbox::new();
    let mut rt = runtime(AppState::new(sb.backend("store"), None, None));
    assert_eq!(ob(&rt).step, Step::Welcome);
    assert!(ob(&rt).probed, "the probe answered");
    assert!(ob(&rt).tools.pass);
    assert!(rt.find("onboarding").is_some());
    for key in ["onb-choice-local", "onb-choice-remote", "onb-choice-new"] {
        assert!(rt.find(key).is_some(), "'{key}' missing");
    }
    assert!(
        rt.find("search-input").is_none(),
        "the vault is built behind the onboarding"
    );
    assert!(
        rt.find("art-welcome").is_some(),
        "the welcome illustration is drawn"
    );

    rt.key(Key::Escape.into());
    rt.frame(3.0);
    rt.frame(4.0);
    assert!(rt.state.onboarding.is_none());
    assert!(rt.find("search-input").is_some());
}

/// An initialized store goes straight to the vault.
#[test]
fn an_initialized_store_skips_the_onboarding() {
    let sb = Sandbox::new();
    sb.add_key("bob@example.invalid");
    sb.add_store("store", "bob@example.invalid");
    let rt = runtime(AppState::new(sb.backend("store"), None, None));
    assert!(rt.state.onboarding.is_none());
    assert!(rt.find("entry:work/acme").is_some());
}

/// A new vault with no passphrase: the step warns, the button says what it will do, and it
/// makes a key, a store encrypted to it and (when asked) its git history, then opens it.
#[test]
fn a_new_vault_without_a_passphrase_warns_then_creates_key_store_and_git() {
    let sb = Sandbox::new();
    let mut rt = runtime(AppState::new(sb.backend("missing"), None, None));
    tap(&mut rt, "onb-choice-new");
    assert_eq!(ob(&rt).step, Step::Create);
    let dest = sb.path("new-store");
    ob_mut(&mut rt).new_dest = dest.clone();
    assert!(
        rt.find("onb-no-passphrase").is_some(),
        "no warning for an empty passphrase"
    );
    assert!(
        rt.accessibility_json()
            .to_string()
            .contains("Create without passphrase")
    );

    // Not an e-mail yet.
    tap(&mut rt, "onb-create");
    assert!(error(&rt).contains("e-mail"), "{}", error(&rt));
    assert!(
        rt.find("onb-error-1").is_some(),
        "the error shows (and shakes)"
    );

    type_into(&mut rt, "onb-email", "alice@example.invalid");
    tap(&mut rt, "onb-create");
    assert_eq!(ob(&rt).step, Step::Git, "error: {}", error(&rt));
    let fpr = ob(&rt).fingerprint.clone().expect("a new key");
    let gpg_id = std::fs::read_to_string(dest.join(".gpg-id")).unwrap();
    assert_eq!(gpg_id.trim(), fpr);
    assert_eq!(ob(&rt).origin, Some(Origin::Created));
    assert!(rt.find("art-git").is_some());

    tap(&mut rt, "onb-git-init");
    assert_eq!(ob(&rt).step, Step::Done, "error: {}", error(&rt));
    assert!(dest.join(".git").is_dir());
    let log = git(&dest, &["log", "--oneline"]);
    assert!(!log.trim().is_empty(), "no commit");
    assert!(ob(&rt).store.as_ref().unwrap().git);
    assert!(rt.find("onb-summary").is_some());
    // Not ~/.password-store: the step says how to point the pass command at it.
    assert!(rt.find("onb-env-cmd").is_some());

    tap(&mut rt, "onb-finish");
    assert!(rt.state.onboarding.is_none());
    assert_eq!(rt.state.store_dir_display, dest.display().to_string());
    assert_eq!(rt.state.unlock.mode, UnlockMode::NoPassphrase);
    assert!(!rt.state.is_locked());
    assert_eq!(
        rt.state.config.store_dir.as_deref(),
        Some(dest.display().to_string().as_str())
    );
    assert!(rt.state.git_status.is_repo);
    assert!(rt.find("list-empty").is_some(), "the new vault is empty");
}

/// A passphrase has to be typed twice alike; the key it makes is protected, and passGUI opens
/// the new vault without locking straight away.
#[test]
fn a_new_vault_with_a_passphrase_checks_the_repeat_and_protects_the_key() {
    let sb = Sandbox::new();
    let mut rt = runtime(AppState::new(sb.backend("missing"), None, None));
    tap(&mut rt, "onb-choice-new");
    let dest = sb.path("vault");
    ob_mut(&mut rt).new_dest = dest.clone();

    type_into(&mut rt, "onb-email", "carol@example.invalid");
    type_into(&mut rt, "onb-passphrase", "tango mango 42");
    assert!(rt.find("onb-no-passphrase").is_none());
    assert!(rt.find("onb-passphrase2").is_some(), "no repeat field");
    type_into(&mut rt, "onb-passphrase2", "tango mango");
    assert!(rt.find("onb-mismatch").is_some());
    tap(&mut rt, "onb-create");
    assert!(error(&rt).contains("don't match"), "{}", error(&rt));
    assert!(!dest.exists(), "a mismatched passphrase made a vault");
    assert!(
        !rt.accessibility_json().to_string().contains("tango mango"),
        "a typed passphrase reached the accessibility tree"
    );

    type_into(&mut rt, "onb-passphrase2", " 42");
    assert!(rt.find("onb-mismatch").is_none());
    tap(&mut rt, "onb-create");
    assert_eq!(ob(&rt).step, Step::Git, "error: {}", error(&rt));
    assert!(
        ob(&rt).passphrase.text.is_empty(),
        "the passphrase is kept after use"
    );

    tap(&mut rt, "onb-git-skip");
    assert_eq!(ob(&rt).step, Step::Done);
    assert!(!dest.join(".git").exists(), "git was turned on anyway");

    tap(&mut rt, "onb-finish");
    assert_eq!(rt.state.unlock.mode, UnlockMode::Passphrase);
    assert!(
        !rt.state.is_locked(),
        "a vault made a moment ago opens unlocked"
    );
}

/// A key already here for the e-mail isn't duplicated: the step offers to use it.
#[test]
fn an_existing_key_for_the_e_mail_is_offered_for_reuse() {
    let sb = Sandbox::new();
    sb.add_key("dave@example.invalid");
    let mut rt = runtime(AppState::new(sb.backend("missing"), None, None));
    tap(&mut rt, "onb-choice-new");
    let dest = sb.path("vault");
    ob_mut(&mut rt).new_dest = dest.clone();
    type_into(&mut rt, "onb-email", "dave@example.invalid");
    tap(&mut rt, "onb-create");
    assert_eq!(ob(&rt).step, Step::Create);
    let fpr = ob(&rt)
        .existing_key
        .clone()
        .expect("the existing key is offered");
    assert!(rt.find("onb-existing-key").is_some());
    assert!(!dest.join(".gpg-id").exists());

    tap(&mut rt, "onb-use-existing");
    assert_eq!(ob(&rt).step, Step::Git, "error: {}", error(&rt));
    let gpg_id = std::fs::read_to_string(dest.join(".gpg-id")).unwrap();
    assert_eq!(gpg_id.trim(), fpr);
}

/// "Use a vault on this computer": folders that aren't stores are refused with a reason; a
/// store opens (offering git when it has none) and its entries show.
#[test]
fn a_local_vault_is_checked_then_opened() {
    let sb = Sandbox::new();
    sb.add_key("erin@example.invalid");
    let store = sb.add_store("elsewhere", "erin@example.invalid");
    std::fs::create_dir_all(sb.path("just-a-folder")).unwrap();
    let mut rt = runtime(AppState::new(sb.backend("missing"), None, None));
    tap(&mut rt, "onb-choice-local");
    assert_eq!(ob(&rt).step, Step::Local);
    assert!(rt.find("art-local").is_some());

    ob_mut(&mut rt).local_path = TextEdit::new(sb.path("nowhere").to_str().unwrap());
    tap(&mut rt, "onb-local-continue");
    assert!(error(&rt).contains("no folder"), "{}", error(&rt));

    ob_mut(&mut rt).local_path = TextEdit::new(sb.path("just-a-folder").to_str().unwrap());
    tap(&mut rt, "onb-local-continue");
    assert!(error(&rt).contains("isn't a pass vault"), "{}", error(&rt));
    assert!(
        rt.find("onb-error-2").is_some(),
        "a second error replays the shake"
    );

    ob_mut(&mut rt).local_path = TextEdit::new(store.to_str().unwrap());
    tap(&mut rt, "onb-local-continue");
    assert_eq!(ob(&rt).step, Step::Git, "error: {}", error(&rt));
    tap(&mut rt, "onb-git-skip");
    let info = ob(&rt).store.clone().unwrap();
    assert_eq!(info.entries, 1);
    assert!(info.missing_keys.is_empty());
    assert!(rt.find("onb-missing-keys").is_none());

    tap(&mut rt, "onb-finish");
    assert!(rt.state.onboarding.is_none());
    assert!(
        rt.find("entry:work/acme").is_some(),
        "the vault's entry isn't listed"
    );
}

/// A store encrypted for a key this computer lacks still opens, with a warning.
#[test]
fn a_vault_for_a_missing_key_warns_on_the_last_step() {
    let sb = Sandbox::new();
    let store = sb.path("foreign");
    std::fs::create_dir_all(&store).unwrap();
    std::fs::write(store.join(".gpg-id"), "nobody@example.invalid\n").unwrap();
    git(&store, &["init", "-q"]);
    let mut rt = runtime(AppState::new(sb.backend("missing"), None, None));
    tap(&mut rt, "onb-choice-local");
    ob_mut(&mut rt).local_path = TextEdit::new(store.to_str().unwrap());
    tap(&mut rt, "onb-local-continue");
    assert_eq!(
        ob(&rt).step,
        Step::Done,
        "a store with git skips the git step"
    );
    assert_eq!(
        ob(&rt).store.as_ref().unwrap().missing_keys,
        vec!["nobody@example.invalid".to_owned()]
    );
    assert!(rt.find("onb-missing-keys").is_some());
}

/// "Clone a vault": a repository is reached and cloned; a full folder and a repository that
/// isn't a store are refused, the latter leaving nothing behind.
#[test]
fn a_remote_vault_is_cloned_and_non_vaults_are_refused() {
    let sb = Sandbox::new();
    sb.add_key("frank@example.invalid");
    let src = sb.add_store("src", "frank@example.invalid");
    sb.pass(&src, &["git", "init"]);
    let bare = sb.path("vault.git");
    git(
        sb.root.path(),
        &[
            "clone",
            "-q",
            "--bare",
            src.to_str().unwrap(),
            bare.to_str().unwrap(),
        ],
    );
    let not_vault = sb.path("not-vault.git");
    git(
        sb.root.path(),
        &["init", "-q", "--bare", not_vault.to_str().unwrap()],
    );

    let mut rt = runtime(AppState::new(sb.backend("missing"), None, None));
    tap(&mut rt, "onb-choice-remote");
    assert_eq!(ob(&rt).step, Step::Remote);
    assert!(rt.find("art-remote").is_some());

    // A folder with something in it.
    let full = sb.path("full");
    std::fs::create_dir_all(&full).unwrap();
    std::fs::write(full.join("keep.txt"), "x").unwrap();
    ob_mut(&mut rt).remote_url = TextEdit::new(bare.to_str().unwrap());
    ob_mut(&mut rt).remote_dest = TextEdit::new(full.to_str().unwrap());
    tap(&mut rt, "onb-remote-clone");
    assert!(error(&rt).contains("already has files"), "{}", error(&rt));
    assert!(full.join("keep.txt").exists());

    // A repository that isn't a pass store.
    let dest = sb.path("clone");
    ob_mut(&mut rt).remote_url = TextEdit::new(not_vault.to_str().unwrap());
    ob_mut(&mut rt).remote_dest = TextEdit::new(dest.to_str().unwrap());
    tap(&mut rt, "onb-remote-clone");
    assert!(error(&rt).contains("isn't a pass vault"), "{}", error(&rt));
    assert!(!dest.exists(), "the refused clone was left behind");

    // The real one: test the connection, then clone.
    ob_mut(&mut rt).remote_url = TextEdit::new(bare.to_str().unwrap());
    tap(&mut rt, "onb-remote-test");
    let report = ob(&rt).remote.clone().expect("a report");
    assert!(report.result.is_ok(), "{:?}", report.result);
    assert!(report.target.is_none(), "a path isn't SSH");
    assert!(rt.find("onb-kex-card").is_some());

    tap(&mut rt, "onb-remote-clone");
    assert_eq!(ob(&rt).step, Step::Done, "error: {}", error(&rt));
    assert_eq!(ob(&rt).origin, Some(Origin::Remote));
    let info = ob(&rt).store.clone().unwrap();
    assert!(info.git && info.initialized);
    assert_eq!(info.entries, 1);

    tap(&mut rt, "onb-finish");
    assert!(rt.find("entry:work/acme").is_some());
    assert!(rt.state.git_status.is_repo);
}

/// Without `pass`, the onboarding starts by saying how to install it on this distro; "Check
/// again" moves on once it's there.
#[test]
fn a_missing_pass_shows_the_install_command() {
    let sb = Sandbox::new();
    let mut rt = runtime(AppState::new(sb.backend("missing"), None, None));
    rt.state.apply_response(
        WorkerResponse::Setup(SetupResponse::Probed {
            tools: Tools {
                pass: false,
                gpg: true,
                git: true,
            },
            install: InstallHint {
                distro: "Pop!_OS 24.04 LTS".into(),
                command: Some("sudo apt install pass".into()),
            },
            stores: Vec::<StoreInfo>::new(),
        }),
        None,
    );
    rt.invalidate();
    rt.frame(3.0);
    rt.frame(5.0);
    assert_eq!(ob(&rt).step, Step::Install);
    assert!(rt.find("art-install").is_some());
    assert!(rt.find("onb-install-cmd").is_some());
    let tree = rt.accessibility_json().to_string();
    assert!(
        tree.contains("sudo apt install pass"),
        "the command isn't shown"
    );
    assert!(tree.contains("Pop!_OS 24.04 LTS"));

    // This machine has pass: checking again moves on.
    tap(&mut rt, "onb-recheck");
    assert_eq!(ob(&rt).step, Step::Welcome);
}

/// Settings' "Switch…" opens the onboarding over a working vault, and closing it returns there.
#[test]
fn settings_opens_the_onboarding_over_a_vault() {
    let mut rt = runtime(AppState::demo(true));
    rt.update(|s, _| s.modal = Some(ModalState::Settings));
    rt.frame(3.0);
    rt.frame(4.0);
    tap(&mut rt, "settings-switch-vault-btn");
    assert!(rt.state.modal.is_none());
    assert!(ob(&rt).over_vault);
    tap(&mut rt, "onb-close");
    rt.frame(5.0);
    assert!(rt.state.onboarding.is_none());
    assert!(rt.find("entry:work/acme-cloud").is_some());
}

/// Closing the setup with no vault behind it says so, and offers the setup again.
#[test]
fn closing_the_setup_without_a_vault_offers_it_again() {
    let sb = Sandbox::new();
    let mut rt = runtime(AppState::new(sb.backend("missing"), None, None));
    assert!(rt.state.onboarding.is_some());
    tap(&mut rt, "onb-close");
    rt.frame(5.0);
    assert!(rt.state.onboarding.is_none());
    assert!(
        rt.accessibility_json().to_string().contains("No vault here"),
        "the empty list doesn't say the vault is missing"
    );
    tap(&mut rt, "list-setup-vault");
    assert_eq!(ob(&rt).step, Step::Welcome);
    assert!(!ob(&rt).over_vault);
}

/// Finishing onboarding writes `config.json` inside the configured `config_dir` (and nowhere
/// when `config_dir` is `None`).
#[test]
fn onboarding_saves_config_only_inside_its_config_dir() {
    let sb = Sandbox::new();
    sb.add_key("cfg@example.invalid");
    let store = sb.add_store("elsewhere", "cfg@example.invalid");
    let cfg_dir = sb.path("config");
    let mut rt = runtime(AppState::new(
        sb.backend("missing"),
        None,
        Some(cfg_dir.clone()),
    ));
    tap(&mut rt, "onb-choice-local");
    ob_mut(&mut rt).local_path = TextEdit::new(store.display().to_string());
    tap(&mut rt, "onb-local-continue");
    assert_eq!(ob(&rt).step, Step::Git, "error: {}", error(&rt));
    tap(&mut rt, "onb-git-skip");
    assert_eq!(ob(&rt).step, Step::Done, "error: {}", error(&rt));
    tap(&mut rt, "onb-finish");
    assert!(rt.state.onboarding.is_none());

    let saved = AppConfig::load_from(&cfg_dir.join("config.json"));
    assert_eq!(
        saved.store_dir.as_deref(),
        Some(store.display().to_string().as_str())
    );
}

/// Every step fits the smallest window: the illustration moves above the step, which scrolls.
#[test]
fn every_step_fits_the_smallest_window() {
    let (w, h) = MIN_WINDOW;
    for step in [
        Step::Install,
        Step::Welcome,
        Step::Local,
        Step::Remote,
        Step::Create,
        Step::Git,
        Step::Done,
    ] {
        let mut state = AppState::demo(true);
        let mut ob = Onboarding::new(false);
        ob.step = step;
        ob.store = Some(StoreInfo {
            path: PathBuf::from("/tmp/vault"),
            exists: true,
            initialized: true,
            ..Default::default()
        });
        state.onboarding = Some(Box::new(ob));
        let mut rt = runtime_sized(state, (w, h));
        rt.frame(3.0);
        for key in ["onboarding", "onb-header", "onb-close", "onb-content"] {
            let Some((r, _)) = rt.presented(key) else {
                panic!("{step:?}: '{key}' not drawn");
            };
            assert!(
                r[0] >= -0.5 && r[0] + r[2] <= w + 0.5,
                "{step:?}: '{key}' {r:?} runs out of a {w}pt-wide window"
            );
        }
        assert!(
            rt.presented("onb-art-panel").is_none(),
            "{step:?}: a narrow window keeps the side panel"
        );
    }
}

/// Opt-in: a clone over real SSH reports the key exchange it negotiated, with advice. Needs a
/// reachable `PASSGUI_SSH_E2E_URL` (an SSH URL of a bare pass repository, key auth, host key
/// already trusted).
#[test]
#[ignore = "needs an SSH server: set PASSGUI_SSH_E2E_URL"]
fn an_ssh_remote_reports_its_key_exchange() {
    let Ok(url) = std::env::var("PASSGUI_SSH_E2E_URL") else {
        return;
    };
    let report = passgui::setup::test_remote(&url);
    assert!(report.result.is_ok(), "{:?}", report.result);
    assert!(report.target.is_some());
    let kex = report.kex.clone().expect("the negotiated key exchange");
    assert!(report.advice.is_some(), "no advice for {kex}");

    let sb = Sandbox::new();
    let mut rt = runtime(AppState::new(sb.backend("missing"), None, None));
    tap(&mut rt, "onb-choice-remote");
    ob_mut(&mut rt).remote_url = TextEdit::new(&url);
    ob_mut(&mut rt).remote_dest = TextEdit::new(sb.path("clone").to_str().unwrap());
    tap(&mut rt, "onb-remote-clone");
    assert_eq!(ob(&rt).step, Step::Done, "error: {}", error(&rt));
    assert_eq!(
        ob(&rt).remote.as_ref().and_then(|r| r.kex.clone()),
        Some(kex.clone())
    );
    // The last step still says how safe the connection was, and suggests ML-KEM when it wasn't.
    assert!(
        rt.find("onb-kex-card").is_some(),
        "no key exchange card on the last step"
    );
    let tree = rt.accessibility_json().to_string();
    assert!(tree.contains(&kex), "the card doesn't name {kex}");
    assert!(tree.contains("ML-KEM"), "no word of ML-KEM for {kex}");
}
