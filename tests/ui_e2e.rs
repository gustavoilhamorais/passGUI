#![forbid(unsafe_code)]

use passgui::app_state::{AppState, GeneratorMode, LockScreen, ModalState};
use passgui::config::ThemeMode;
use passgui::ui::lock::{self, OPEN_SECS};
use passgui::ui::splash::{self, SPLASH_SECS};
use passgui::ui::{DEFAULT_WINDOW, Layout, MAX_WINDOW, MIN_WINDOW, view};
use passgui::unlock::UnlockMode;
use passgui::vault::PassBackend;
use rune::{Env, Key, Runtime, TextEdit};
use std::io::Write;
use std::process::{Command, Stdio};
use tempfile::TempDir;

const LOCK_PASS: &str = "correct horse battery";

fn create_test_backend() -> (TempDir, PassBackend) {
    create_backend(None)
}

/// A pass store with two entries, whose GPG key has `passphrase` (or none).
fn create_backend(passphrase: Option<&str>) -> (TempDir, PassBackend) {
    let root = TempDir::new().expect("tempdir");
    let gnupg = root.path().join("gnupg");
    let store = root.path().join("store");
    std::fs::create_dir_all(&gnupg).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&gnupg, std::fs::Permissions::from_mode(0o700)).unwrap();
    }

    let protection = match passphrase {
        Some(p) => format!("Passphrase: {p}"),
        None => "%no-protection".to_owned(),
    };
    let batch = format!(
        "Key-Type: RSA\nKey-Length: 2048\nName-Real: PassGUI UI Test\n\
         Name-Email: ui-test@example.invalid\nExpire-Date: 0\n{protection}\n%commit\n"
    );
    let mut child = Command::new("gpg")
        .env("GNUPGHOME", &gnupg)
        .args(["--batch", "--pinentry-mode", "loopback", "--gen-key"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(batch.as_bytes())
        .unwrap();
    assert!(child.wait_with_output().unwrap().status.success());

    assert!(
        Command::new("pass")
            .env("GNUPGHOME", &gnupg)
            .env("PASSWORD_STORE_DIR", &store)
            .args(["init", "ui-test@example.invalid"])
            .output()
            .unwrap()
            .status
            .success()
    );

    let backend = PassBackend::new(store, Some(gnupg));
    backend
        .insert_multiline(
            "work/acme-cloud",
            "V4ult!Pass#99\nlogin: alice@example.org\nurl: https://acme.example.org\notpauth://totp/Acme:alice?secret=JBSWY3DPEHPK3PXP\nnotes:\nPrimary cloud login\n",
            false,
        )
        .unwrap();
    backend
        .insert_multiline(
            "personal/example-mail",
            "MailP@ss12345\nlogin: user@example.net\n",
            false,
        )
        .unwrap();
    (root, backend)
}

fn tap(rt: &mut Runtime<AppState>, key: &str) {
    rt.frame(0.0);
    let (x, y) = rt
        .find(key)
        .unwrap_or_else(|| panic!("element '{key}' not found in view"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
}

fn tap_at(rt: &mut Runtime<AppState>, x: f32, y: f32) {
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
}

fn type_text(rt: &mut Runtime<AppState>, text: &str) {
    rt.key(Key::Text(text.to_owned()).into());
    rt.frame(1.0 / 60.0);
}

fn press_enter(rt: &mut Runtime<AppState>) {
    rt.key(Key::Enter.into());
    rt.frame(1.0 / 60.0);
}

fn runtime_with(state: AppState) -> Runtime<AppState> {
    let env = Env {
        system_dark: true,
        scale: 1.0,
    };
    let mut rt = Runtime::new(state, view, (1080.0, 680.0), env);
    rt.frame(0.0);
    rt
}

fn demo_runtime() -> Runtime<AppState> {
    demo_runtime_with(AppState::demo(true))
}

fn demo_runtime_with(state: AppState) -> Runtime<AppState> {
    let env = Env {
        system_dark: true,
        scale: 1.0,
    };
    let mut rt = Runtime::new(state, view, (1080.0, 680.0), env);
    rt.frame(0.0);
    rt
}

/// The launch splash covers the window; a press skips it without reaching the UI behind, and
/// otherwise it holds for `SPLASH_SECS` from its first poll.
#[test]
fn splash_covers_the_window_until_skipped_or_timed_out() {
    let mut state = AppState::demo(true);
    state.splash = true;
    let mut rt = demo_runtime_with(state);
    assert!(rt.find("splash").is_some());

    tap(&mut rt, "folder:work");
    assert!(!rt.state.splash, "a press should skip the splash");
    assert_eq!(
        rt.state.selected_folder, None,
        "splash press reached the sidebar"
    );

    let mut s = AppState::demo(true);
    assert_eq!(splash::remaining(&mut s, 0.0), None);
    s.splash = true;
    assert_eq!(splash::remaining(&mut s, 10.0), Some(SPLASH_SECS));
    assert_eq!(splash::remaining(&mut s, 10.5), Some(SPLASH_SECS - 0.5));
    assert_eq!(
        splash::remaining(&mut s, 10.0 + SPLASH_SECS + 1.0),
        Some(0.0)
    );
}

/// While a modal is open, presses on its card or on the dimmed backdrop must never reach the
/// panes drawn behind it.
#[test]
fn modal_blocks_pointer_input_to_the_ui_behind_it() {
    let mut rt = demo_runtime();
    tap(&mut rt, "open-settings-btn");
    assert!(matches!(rt.state.modal, Some(ModalState::Settings)));

    // Backdrop: the sidebar's "work" folder sits beside the card, under the scrim.
    tap(&mut rt, "folder:work");
    assert_eq!(
        rt.state.selected_folder, None,
        "backdrop press reached the sidebar"
    );
    assert!(matches!(rt.state.modal, Some(ModalState::Settings)));

    // Card: a press in the card's left padding, level with a list row drawn under the card.
    let (card, _) = rt.presented("settings-modal").expect("settings card drawn");
    let x = card[0] + 6.0;
    let row_y = ["entry:personal/example-mail", "entry:work/ci-deploy-key"]
        .iter()
        .filter_map(|k| rt.find(k))
        .map(|(_, y)| y)
        .find(|y| *y > card[1] + 8.0 && *y < card[1] + card[3] - 8.0)
        .expect("a list row lies under the settings card");
    let selected = rt.state.selected_path.clone();
    tap_at(&mut rt, x, row_y);
    assert_eq!(
        rt.state.selected_path, selected,
        "card press reached the list row behind it"
    );
    assert!(matches!(rt.state.modal, Some(ModalState::Settings)));
}

/// Settings → Passkeys → Import asks for a file, and a file it can't import says why on top of
/// the Settings dialog, which stays open, not under its backdrop where nobody sees it.
#[test]
fn settings_import_shows_its_error_above_the_dialog() {
    let mut rt = runtime_sized(AppState::demo(true), (1080.0, 1600.0));
    tap(&mut rt, "open-settings-btn");
    tap(&mut rt, "settings-passkeys-import-btn");
    let (kind, options) = rt.file_dialog().expect("Import asks for a file");
    assert_eq!(kind, rune::FileDialogKind::Open);
    assert_eq!(options.title, "Import passkeys");

    let dir = TempDir::new().unwrap();
    let file = dir.path().join("bitwarden_encrypted_export.json");
    std::fs::write(
        &file,
        r#"{"encrypted": true, "passwordProtected": true, "data": "x"}"#,
    )
    .unwrap();
    rt.resolve_file_dialog(Some(file)).unwrap();
    rt.frame(1.0 / 60.0);

    let toast = rt.state.toast.as_ref().expect("an error toast");
    assert!(toast.is_error && toast.message.contains("encrypted"));
    assert!(matches!(rt.state.modal, Some(ModalState::Settings)));
    let (r, _) = rt.presented("status-toast").expect("the toast is drawn");
    let keys: Vec<String> = rt
        .elements_at(r[0] + r[2] / 2.0, r[1] + r[3] / 2.0)
        .iter()
        .filter_map(|p| p.key().map(str::to_owned))
        .collect();
    let at = |k: &str| keys.iter().position(|x| x == k);
    assert!(
        at("status-toast").unwrap() < at("modal-backdrop").expect("the backdrop is under it"),
        "the toast is drawn under the dialog's backdrop: {keys:?}"
    );
}

/// In a window too short for the whole Settings card, the card still fits on screen (its body
/// scrolls) so the close and Done buttons stay reachable.
#[test]
fn settings_modal_fits_a_short_window() {
    const WIN_H: f32 = 480.0;
    let env = Env {
        system_dark: true,
        scale: 1.0,
    };
    let mut rt = Runtime::new(AppState::demo(true), view, (Layout::WIDE_MIN_W, WIN_H), env);
    rt.frame(0.0);
    tap(&mut rt, "open-settings-btn");
    rt.frame(1.0);

    let (card, _) = rt.presented("settings-modal").expect("settings card drawn");
    assert!(
        card[1] >= 0.0 && card[1] + card[3] <= WIN_H,
        "settings card {card:?} overflows a {WIN_H}pt window"
    );
    for key in ["settings-modal-x", "settings-close-btn"] {
        let (_, y) = rt.find(key).expect("button drawn");
        assert!(y > 0.0 && y < WIN_H, "{key} is off screen at y={y}");
    }
    tap(&mut rt, "settings-close-btn");
    assert!(rt.state.modal.is_none());
}

#[test]
fn headless_ui_full_e2e_flow() {
    let (_tmp, backend) = create_test_backend();
    // Sync mode (worker = None) makes Runtime interactions deterministic in headless tests.
    let state = AppState::new(backend.clone(), None, None);
    let env = Env {
        system_dark: true,
        scale: 1.0,
    };
    let mut rt = Runtime::new(state, view, (1080.0, 680.0), env);
    rt.frame(0.0);

    // 1. Vault loaded with 2 entries.
    assert_eq!(rt.state.entries.len(), 2);

    // 2. Live search-as-you-type filters immediately without pressing Enter.
    rt.state.search = rune::TextEdit::new("mail");
    // Trigger a view rebuild via a UI interaction (sort toggle) to verify live_indices uses search.text.
    tap(&mut rt, "sort-btn");
    assert!(rt.find("entry:personal/example-mail").is_some());
    assert!(rt.find("entry:work/acme-cloud").is_none());
    rt.state.search = rune::TextEdit::new("");
    tap(&mut rt, "sort-btn");
    tap(&mut rt, "sort-btn");

    // 3. Filter by folder "work".
    tap(&mut rt, "folder:work");
    assert_eq!(rt.state.filtered_indices.len(), 1);

    // 3. Select entry -> decrypts -> masked by default.
    tap(&mut rt, "entry:work/acme-cloud");
    assert!(rt.state.active_entry.is_some());
    assert!(!rt.state.password_revealed);

    // 4. Accessibility tree must NOT leak the plaintext password while masked!
    let a11y_masked = rt.accessibility_json().to_string();
    assert!(
        !a11y_masked.contains("V4ult!Pass#99"),
        "masked password leaked into accessibility tree!"
    );

    // 5. Reveal password -> then hide again.
    tap(&mut rt, "reveal-password-btn");
    assert!(rt.state.password_revealed);
    tap(&mut rt, "reveal-password-btn");
    assert!(!rt.state.password_revealed);

    // 6. Copy password & copy TOTP (sets clipboard countdown).
    tap(&mut rt, "copy-password-btn");
    assert!(rt.state.clipboard_secret.is_some());
    tap(&mut rt, "copy-totp-btn");
    assert!(rt.state.clipboard_secret.is_some());

    // 7. Open Generator modal, switch to Passphrase, regenerate, close.
    tap(&mut rt, "open-generator");
    assert!(matches!(rt.state.modal, Some(ModalState::Generator(_))));
    tap(&mut rt, "gen-mode-phrase");
    if let Some(ModalState::Generator(g)) = &rt.state.modal {
        assert_eq!(g.mode, GeneratorMode::Passphrase);
        assert!(g.preview.contains('-'));
    } else {
        panic!("expected generator modal");
    }
    tap(&mut rt, "gen-close-btn");
    assert!(rt.state.modal.is_none());

    // 8. Open Settings modal, pick themes explicitly, close.
    tap(&mut rt, "open-settings-btn");
    assert!(matches!(rt.state.modal, Some(ModalState::Settings)));
    tap(&mut rt, "settings-theme-light");
    assert_eq!(rt.state.config.theme, ThemeMode::Light);
    tap(&mut rt, "settings-theme-dark");
    assert_eq!(rt.state.config.theme, ThemeMode::Dark);
    assert!(!rt.state.config.start_in_background);
    tap(&mut rt, "settings-start-bg-btn");
    assert!(rt.state.config.start_in_background);
    tap(&mut rt, "settings-start-bg-btn");
    assert!(!rt.state.config.start_in_background);
    tap(&mut rt, "settings-close-btn");
    assert!(rt.state.modal.is_none());

    // 9. Create a new entry via Editor modal and verify it persists in real pass store.
    tap(&mut rt, "folder-all");
    tap(&mut rt, "new-entry-btn");
    assert!(matches!(rt.state.modal, Some(ModalState::Editor(_))));
    if let Some(ModalState::Editor(ed)) = rt.state.modal.as_mut() {
        ed.path = rune::TextEdit::new("personal/new-service");
        ed.username = rune::TextEdit::new("newuser@example.org");
        ed.password = rune::TextEdit::new("Cr3ated-In-UI!99");
        ed.url = rune::TextEdit::new("https://new.example.org");
    }
    rt.frame(1.0 / 60.0);
    tap(&mut rt, "editor-save-btn");
    assert!(rt.state.modal.is_none());
    assert_eq!(rt.state.entries.len(), 3);
    assert!(
        backend
            .show("personal/new-service")
            .unwrap()
            .contains("Cr3ated-In-UI!99")
    );

    // 10. Delete the newly created entry via Delete Confirmation modal.
    tap(&mut rt, "delete-entry-btn");
    assert!(matches!(
        rt.state.modal,
        Some(ModalState::ConfirmDelete { .. })
    ));
    tap(&mut rt, "delete-confirm-btn");
    assert!(rt.state.modal.is_none());
    assert_eq!(rt.state.entries.len(), 2);

    // 11. Lock vault via Lock button -> wipes active entry.
    tap(&mut rt, "entry:work/acme-cloud");
    assert!(rt.state.active_entry.is_some());
    tap(&mut rt, "lock-vault-btn");
    assert!(rt.state.active_entry.is_none());
}

/// A key with a passphrase puts the lock screen up at launch, with nothing of the vault behind
/// it; a wrong passphrase keeps it shut, and the right one opens it onto a working vault.
#[test]
fn passphrase_key_locks_at_launch_and_opens_with_the_right_passphrase() {
    let (_tmp, backend) = create_backend(Some(LOCK_PASS));
    let mut rt = runtime_with(AppState::new(backend, None, None));
    assert_eq!(rt.state.unlock.mode, UnlockMode::Passphrase);
    assert!(rt.state.is_locked());
    assert!(rt.find("lock-screen").is_some());
    assert!(
        rt.find("folder:work").is_none(),
        "the vault is drawn behind the lock screen"
    );
    assert!(
        !rt.accessibility_json().to_string().contains("acme-cloud"),
        "entry names leak past the lock screen"
    );
    assert!(rt.has_secure_focus(), "the passphrase field takes focus");

    type_text(&mut rt, "not it");
    press_enter(&mut rt);
    let lock = rt.state.lock.as_ref().expect("still locked");
    assert_eq!(lock.failures, 1);
    assert!(lock.passphrase.text.is_empty(), "the field clears");
    assert!(rt.state.is_locked());
    assert!(
        rt.find("lock-field-1").is_some(),
        "the field replays its shake"
    );

    type_text(&mut rt, LOCK_PASS);
    assert!(
        !rt.accessibility_json().to_string().contains(LOCK_PASS),
        "the typed passphrase reached the accessibility tree"
    );
    press_enter(&mut rt);
    assert!(!rt.state.is_locked());
    assert!(rt.state.lock.as_ref().is_some_and(|l| l.opening));
    assert!(
        rt.find("folder:work").is_some(),
        "the vault comes back under the opening lock"
    );
    assert!(rt.find("lock-mark-open").is_some());

    assert_eq!(lock::remaining(&mut rt.state, 10.0), Some(OPEN_SECS));
    assert_eq!(lock::remaining(&mut rt.state, 10.0 + OPEN_SECS), Some(0.0));
    rt.state.finish_unlock();
    rt.invalidate();
    // Let the lock screen's exit play out.
    rt.frame(2.0);
    rt.frame(3.0);
    assert!(rt.state.lock.is_none());
    assert!(rt.presented("lock-screen").is_none());
    assert!(rt.find("keyring-warning").is_none());

    // gpg-agent holds the passphrase now: entries decrypt without asking.
    tap(&mut rt, "entry:work/acme-cloud");
    assert!(
        rt.state.active_entry.is_some(),
        "selected={:?} decrypting={} toast={:?} lock={} presented={:?}",
        rt.state.selected_path,
        rt.state.decrypting,
        rt.state.toast.as_ref().map(|t| t.message.clone()),
        rt.state.lock.is_some(),
        rt.presented("lock-screen").map(|p| p.0),
    );

    tap(&mut rt, "lock-vault-btn");
    assert!(rt.state.is_locked());
    assert!(rt.state.active_entry.is_none());
    assert!(rt.find("lock-screen").is_some());
}

/// When gpg-agent forgets the passphrase behind passGUI's back (its cache expires), the next
/// decrypt puts the lock screen up instead of letting gpg prompt, and finishes after unlocking.
#[test]
fn a_decrypt_after_gpg_agent_forgets_brings_the_lock_back_then_finishes() {
    let (_tmp, backend) = create_backend(Some(LOCK_PASS));
    let mut state = AppState::new(backend.clone(), None, None);
    state.lock.as_mut().expect("locked at launch").passphrase = TextEdit::new(LOCK_PASS).secure();
    state.submit_unlock();
    state.finish_unlock();
    assert!(state.lock.is_none());
    backend.lock_gpg_agent().unwrap();

    let mut rt = runtime_with(state);
    tap(&mut rt, "entry:work/acme-cloud");
    assert!(rt.state.is_locked(), "the lock screen didn't come back");
    assert!(rt.state.active_entry.is_none());
    assert!(rt.state.wants_window, "a hidden window should open for it");

    rt.state.lock.as_mut().unwrap().passphrase = TextEdit::new(LOCK_PASS).secure();
    rt.state.submit_unlock();
    assert!(
        rt.state.active_entry.is_some(),
        "the decrypt that found the key locked runs once it opens"
    );
}

/// The launch splash and the lock screen share one layout, so the splash fades into the lock
/// screen; the splash still skips on a press with the lock screen under it.
#[test]
fn splash_hands_over_to_the_lock_screen() {
    let mut state = AppState::demo(true);
    state.unlock.mode = UnlockMode::Passphrase;
    state.active_entry = None;
    state.lock = Some(LockScreen::new());
    state.splash = true;
    let mut rt = demo_runtime_with(state);
    // Past the splash's entrance, with its mark at rest.
    rt.frame(1.0);
    let (lock_mark, _) = rt.presented("lock-mark").expect("lock mark drawn");
    let (splash_mark, _) = rt.presented("splash-mark").expect("splash mark drawn");
    assert_eq!(
        (lock_mark[0], lock_mark[1]),
        (splash_mark[0], splash_mark[1]),
        "the splash and the lock screen don't line up"
    );
    tap(&mut rt, "lock-passphrase");
    assert!(!rt.state.splash, "a press should skip the splash");
    assert!(rt.state.is_locked());
}

/// While the desktop keyring unlocks the vault, the sidebar and Settings say so and lead to the
/// dialog that explains it; locking puts up no lock screen.
#[test]
fn keyring_unlock_is_flagged_and_explained() {
    let mut state = AppState::demo(true);
    state.unlock.mode = UnlockMode::Keyring;
    let mut rt = demo_runtime_with(state);

    tap(&mut rt, "keyring-warning");
    assert!(matches!(rt.state.modal, Some(ModalState::Keyring(_))));
    assert!(rt.find("keyring-passphrase").is_some());
    tap(&mut rt, "keyring-keep-btn");
    assert!(rt.state.modal.is_none());

    tap(&mut rt, "open-settings-btn");
    assert!(rt.find("settings-keyring-callout").is_some());
    tap(&mut rt, "settings-keyring-btn");
    assert!(matches!(rt.state.modal, Some(ModalState::Keyring(_))));
    tap(&mut rt, "keyring-keep-btn");

    tap(&mut rt, "lock-vault-btn");
    assert!(rt.state.lock.is_none());
    assert!(rt.find("lock-screen").is_none());
}

/// The keyring dialog proves the passphrase is known before turning keyring unlock off: a
/// wrong one shakes the field and changes nothing; the right one switches to the lock screen.
#[test]
fn keyring_dialog_checks_the_passphrase_before_switching() {
    let (tmp, backend) = create_backend(Some(LOCK_PASS));
    let conf = tmp.path().join("gnupg").join("gpg-agent.conf");
    let mut state = AppState::new(backend, None, None);
    // As if pinentry had saved the passphrase in the keyring.
    state.lock = None;
    state.unlock.mode = UnlockMode::Keyring;
    let mut rt = runtime_with(state);

    tap(&mut rt, "keyring-warning");
    assert!(
        rt.has_secure_focus(),
        "the dialog's passphrase field takes focus"
    );
    type_text(&mut rt, "not it");
    press_enter(&mut rt);
    let Some(ModalState::Keyring(m)) = &rt.state.modal else {
        panic!("the keyring dialog closed on a wrong passphrase");
    };
    assert_eq!(m.failures, 1);
    assert!(m.error.is_some());
    assert!(rt.find("keyring-error").is_some());
    assert!(rt.find("keyring-field-1").is_some());
    assert!(
        !std::fs::read_to_string(&conf)
            .unwrap_or_default()
            .contains("no-allow-external-cache"),
        "a wrong passphrase changed gpg-agent.conf"
    );

    type_text(&mut rt, LOCK_PASS);
    tap(&mut rt, "keyring-require-btn");
    assert!(rt.state.modal.is_none());
    assert_eq!(rt.state.unlock.mode, UnlockMode::Passphrase);
    assert!(
        std::fs::read_to_string(&conf)
            .unwrap()
            .contains("no-allow-external-cache")
    );
    assert!(rt.find("keyring-warning").is_none());
    assert!(
        !rt.state.is_locked(),
        "the vault stays open after switching"
    );
}

fn runtime_sized(state: AppState, size: (f32, f32)) -> Runtime<AppState> {
    let env = Env {
        system_dark: true,
        scale: 1.0,
    };
    let mut rt = Runtime::new(state, view, size, env);
    rt.frame(0.0);
    rt.frame(1.0);
    rt
}

/// The drawn rect of `key`, asserted to lie inside a `w`-wide window (and, with `h`, inside its
/// height too).
fn assert_inside(rt: &Runtime<AppState>, key: &str, w: f32, h: Option<f32>) {
    let Some((r, _)) = rt.presented(key) else {
        panic!("'{key}' not drawn in a {w}pt-wide window");
    };
    assert!(
        r[0] >= -0.5 && r[0] + r[2] <= w + 0.5,
        "'{key}' {r:?} runs out of a {w}pt-wide window"
    );
    if let Some(h) = h {
        assert!(
            r[1] >= -0.5 && r[1] + r[3] <= h + 0.5,
            "'{key}' {r:?} runs out of a {h}pt-tall window"
        );
    }
}

/// The size limits hold the default size, and every layout fits the limits.
#[test]
fn window_limits_bracket_the_default_and_the_layouts() {
    assert!(MIN_WINDOW.0 <= DEFAULT_WINDOW.0 && DEFAULT_WINDOW.0 <= MAX_WINDOW.0);
    assert!(MIN_WINDOW.1 <= DEFAULT_WINDOW.1 && DEFAULT_WINDOW.1 <= MAX_WINDOW.1);
    assert_eq!(Layout::for_width(MIN_WINDOW.0), Layout::Narrow);
    assert_eq!(Layout::for_width(Layout::COMPACT_MIN_W), Layout::Compact);
    assert_eq!(Layout::for_width(DEFAULT_WINDOW.0), Layout::Wide);
    assert_eq!(Layout::for_width(MAX_WINDOW.0), Layout::Wide);
}

/// From the smallest to the largest window, the panes for that width are the ones drawn and
/// nothing of them runs out of the window.
#[test]
fn every_window_size_lays_the_panes_out_inside_it() {
    let widths = [
        MIN_WINDOW.0,
        560.0,
        Layout::COMPACT_MIN_W - 1.0,
        Layout::COMPACT_MIN_W,
        820.0,
        Layout::WIDE_MIN_W - 1.0,
        Layout::WIDE_MIN_W,
        DEFAULT_WINDOW.0,
        MAX_WINDOW.0,
    ];
    for w in widths {
        for h in [MIN_WINDOW.1, DEFAULT_WINDOW.1, MAX_WINDOW.1] {
            let rt = runtime_sized(AppState::demo(true), (w, h));
            let layout = Layout::for_width(w);
            let has = |k: &str| rt.find(k).is_some();
            match layout {
                Layout::Wide => {
                    assert!(has("sidebar") && has("list-pane") && has("detail-pane"));
                    assert!(!has("sidebar-toggle-btn") && !has("detail-back-btn"));
                }
                Layout::Compact => {
                    assert!(!has("sidebar") && has("list-pane") && has("detail-pane"));
                    assert!(has("sidebar-toggle-btn") && !has("detail-back-btn"));
                }
                Layout::Narrow => {
                    // The demo has an entry open: it replaces the list.
                    assert!(!has("sidebar") && !has("list-pane") && has("detail-pane"));
                    assert!(has("detail-back-btn"));
                }
            }
            // Chrome stays fully on screen; scrolled content only has to fit the width.
            for key in [
                "status-bar",
                "detail-header",
                "detail-back-btn",
                "edit-entry-btn",
                "delete-entry-btn",
            ] {
                if rt.find(key).is_some() {
                    assert_inside(&rt, key, w, Some(h));
                }
            }
            for key in [
                "copy-password-btn",
                "reveal-password-btn",
                "copy-totp-btn",
                "detail-title",
            ] {
                assert_inside(&rt, key, w, None);
            }
            if layout != Layout::Narrow {
                for key in ["list-header", "sort-btn", "deep-search-btn", "search-bar"] {
                    assert_inside(&rt, key, w, Some(h));
                }
            }
            if layout == Layout::Wide {
                for key in ["sidebar-footer", "open-settings-btn", "new-entry-btn"] {
                    assert_inside(&rt, key, w, Some(h));
                }
            }
        }
    }
}

/// A narrow window shows one pane at a time: the open entry has a way back to the list, which
/// closes it, and picking another entry opens it in the list's place.
#[test]
fn narrow_window_shows_the_list_or_the_entry() {
    let mut rt = runtime_sized(AppState::demo(true), (MIN_WINDOW.0, 640.0));
    assert!(rt.find("detail-pane").is_some() && rt.find("list-pane").is_none());

    tap(&mut rt, "detail-back-btn");
    assert_eq!(rt.state.selected_path, None);
    assert!(
        rt.state.active_entry.is_none(),
        "going back keeps the entry decrypted"
    );
    rt.frame(1.0);
    assert!(rt.find("list-pane").is_some() && rt.find("detail-pane").is_none());
    assert_inside(&rt, "list-header", MIN_WINDOW.0, Some(640.0));
    assert_inside(&rt, "sort-btn", MIN_WINDOW.0, Some(640.0));
    assert_inside(&rt, "entry:work/acme-cloud", MIN_WINDOW.0, None);

    tap(&mut rt, "entry:work/acme-cloud");
    assert_eq!(rt.state.selected_path.as_deref(), Some("work/acme-cloud"));
    rt.frame(1.0);
    // No backend in the demo: the entry stays "decrypting", which still has the way back.
    assert!(rt.find("detail-decrypting").is_some() && rt.find("list-pane").is_none());
    tap(&mut rt, "detail-back-btn");
    assert_eq!(rt.state.selected_path, None);

    // Widening the window brings the panes back side by side, sidebar included.
    rt.set_viewport(DEFAULT_WINDOW, 1.0);
    rt.frame(2.0);
    for key in ["sidebar", "list-pane", "detail-empty"] {
        assert!(rt.find(key).is_some(), "{key} missing after widening");
    }
}

/// Without room for the docked sidebar, its button slides it in over the panes; its actions,
/// a press beside it, and Escape slide it away, and no press reaches the panes under it.
#[test]
fn compact_window_slides_the_sidebar_in() {
    let (w, h) = (820.0, 640.0);
    let mut rt = runtime_sized(AppState::demo(true), (w, h));
    assert!(rt.find("sidebar").is_none());

    tap(&mut rt, "sidebar-toggle-btn");
    assert!(rt.state.sidebar_open);
    rt.frame(1.0);
    assert!(rt.find("sidebar-drawer").is_some());
    assert_inside(&rt, "sidebar", w, Some(h));
    assert_inside(&rt, "sidebar-footer", w, Some(h));

    tap(&mut rt, "folder:work");
    assert_eq!(rt.state.selected_folder.as_deref(), Some("work"));
    assert!(
        !rt.state.sidebar_open,
        "picking a folder leaves the drawer open"
    );
    rt.frame(2.0);
    assert!(rt.find("sidebar-drawer").is_none());

    // A press beside the drawer closes it without selecting what lies under it.
    tap(&mut rt, "sidebar-toggle-btn");
    rt.frame(3.0);
    let selected = rt.state.selected_path.clone();
    let (x, y) = rt
        .find("entry:work/ci-deploy-key")
        .expect("list row under the scrim");
    tap_at(&mut rt, x, y);
    assert!(
        !rt.state.sidebar_open,
        "a press outside leaves the drawer open"
    );
    assert_eq!(
        rt.state.selected_path, selected,
        "the press reached the list"
    );

    // Escape closes it too.
    tap(&mut rt, "sidebar-toggle-btn");
    rt.frame(4.0);
    assert!(rt.state.sidebar_open);
    rt.key(Key::Escape.into());
    rt.frame(5.0);
    assert!(!rt.state.sidebar_open, "Escape leaves the drawer open");

    // Its dialogs open with it out of the way.
    tap(&mut rt, "sidebar-toggle-btn");
    rt.frame(6.0);
    tap(&mut rt, "open-settings-btn");
    assert!(matches!(rt.state.modal, Some(ModalState::Settings)));
    assert!(!rt.state.sidebar_open);
}

/// Opens one dialog on a state.
type OpenDialog = fn(&mut AppState);

/// Every dialog fits the smallest window, narrowing and scrolling as it must.
#[test]
fn every_dialog_fits_the_smallest_window() {
    let (w, h) = MIN_WINDOW;
    let dialogs: [(&str, OpenDialog); 7] = [
        ("settings-modal", |s| s.modal = Some(ModalState::Settings)),
        ("generator-modal", |s| {
            let gm = passgui::app_state::GeneratorModal::new(
                s.config.password_defaults.clone(),
                s.config.passphrase_defaults.clone(),
            );
            s.modal = Some(ModalState::Generator(gm));
        }),
        ("editor-modal", |s| {
            s.modal = Some(ModalState::Editor(Box::new(
                passgui::app_state::EditorModal::new_entry(Some("work")),
            )));
        }),
        ("confirm-delete-modal", |s| {
            s.modal = Some(ModalState::ConfirmDelete {
                path: "work/acme-cloud".into(),
            });
        }),
        ("rename-modal", |s| {
            s.modal = Some(ModalState::Rename(Box::new(
                passgui::app_state::RenameModal {
                    old_path: "work/acme-cloud".into(),
                    new_path: TextEdit::new("work/acme-cloud"),
                    duplicate: false,
                },
            )));
        }),
        ("keyring-modal", |s| s.open_keyring_modal()),
        ("update-modal", |s| {
            let art = passgui::update::manifest::Artifact {
                kind: passgui::update::manifest::ArtifactKind::AppImage,
                os: Some("linux".into()),
                arch: Some("x86_64".into()),
                browser: None,
                file: "passGUI-0.4.2-x86_64.AppImage".into(),
                size: 16_239_096,
                sha256: [0u8; 32],
                sha256_hex: "0".repeat(64),
            };
            s.update.package = passgui::update::package::Package::AppImage;
            s.update.launched_appimage = Some(passgui::update::install::LaunchedAppImage::demo());
            s.update.appimage_reason = None;
            s.update.status = passgui::update::worker::UpdateStatus::Available(
                passgui::update::worker::AvailableUpdate {
                    tag: "v0.4.2".into(),
                    manifest: passgui::update::manifest::VerifiedManifest {
                        schema: 1,
                        product: "passgui".into(),
                        version: passgui::update::version::Version::new(0, 4, 2),
                        commit: "0123456789abcdef0123456789abcdef01234567".into(),
                        expires: 1_900_000_000,
                        artifacts: vec![art.clone()],
                    },
                    artifact: Some(art),
                    extensions: Vec::new(),
                },
            );
            s.modal = Some(ModalState::Update);
        }),
    ];
    for (key, open) in dialogs {
        let mut rt = runtime_sized(AppState::demo(true), (w, h));
        rt.update(|s, _| open(s));
        rt.frame(2.0);
        rt.frame(3.0);
        assert_inside(&rt, key, w, Some(h));
        assert_inside(&rt, &format!("{key}-x"), w, Some(h));
    }
}

/// passGUI never stays maximized: each maximize the window reports is undone once, through
/// the app's poll hook.
#[test]
fn a_maximized_window_is_restored() {
    let mut s = AppState::demo(true);
    assert!(!s.should_unmaximize(false));
    assert!(s.should_unmaximize(true));
    assert!(!s.should_unmaximize(true), "asked twice for one maximize");
    assert!(!s.should_unmaximize(false));
    assert!(s.should_unmaximize(true), "a second maximize is kept");

    let mut rt = demo_runtime();
    rt.poll = Some(passgui::ui::poll);
    rt.frame(1.0);
    assert!(!rt.state.unmaximize_pending);
    rt.set_maximized(true);
    rt.frame(2.0);
    assert!(rt.state.unmaximize_pending, "poll ignored the maximize");
    rt.set_maximized(false);
    rt.frame(3.0);
    assert!(!rt.state.unmaximize_pending);
}

#[test]
fn flatpak_browser_card_opens_confirmation_dialog_and_cancels_back_to_settings() {
    use passgui::browser::flatpak::{FlatpakState, FlatpakStatus, override_diff};
    use passgui::browser::hosts::Setup;
    use std::path::PathBuf;

    let mut state = AppState::demo(true);
    state.browser_setup = Setup {
        detected: vec!["Firefox"],
        registered: vec![],
        host_installed: true,
        relay_installed: true,
        flatpak: vec![FlatpakStatus {
            app_id: "com.google.Chrome",
            name: "Google Chrome (Flatpak)",
            state: FlatpakState::NotEnabled,
            override_path: PathBuf::from(
                "/home/demo/.local/share/flatpak/overrides/com.google.Chrome",
            ),
            override_diff: override_diff(None),
            existing_override: None,
            manifest_path: PathBuf::from(
                "/home/demo/.var/app/com.google.Chrome/config/google-chrome/NativeMessagingHosts/io.github.passgui.json",
            ),
        }],
    };
    state.modal = Some(ModalState::Settings);

    let mut rt = runtime_sized(state, (1080.0, 1600.0));
    rt.frame(1.0);
    assert!(
        rt.find("settings-flatpak-card-com.google.Chrome").is_some(),
        "Flatpak browser card should render in Settings"
    );

    tap(&mut rt, "settings-flatpak-setup-com.google.Chrome");
    assert!(matches!(
        rt.state.modal,
        Some(ModalState::ConfirmFlatpakBrowser(_))
    ));
    assert!(rt.find("confirm-flatpak-browser-modal").is_some());
    assert!(rt.find("flatpak-override-diff").is_some());

    tap(&mut rt, "flatpak-confirm-cancel-btn");
    assert!(matches!(rt.state.modal, Some(ModalState::Settings)));
}

fn sample_available_update(
    kind: passgui::update::manifest::ArtifactKind,
    file: &str,
) -> passgui::update::worker::AvailableUpdate {
    let art = passgui::update::manifest::Artifact {
        kind,
        os: Some("linux".into()),
        arch: Some("x86_64".into()),
        browser: None,
        file: file.into(),
        size: 16_239_096,
        sha256: [0u8; 32],
        sha256_hex: "0".repeat(64),
    };
    passgui::update::worker::AvailableUpdate {
        tag: "v0.4.2".into(),
        manifest: passgui::update::manifest::VerifiedManifest {
            schema: 1,
            product: "passgui".into(),
            version: passgui::update::version::Version::new(0, 4, 2),
            commit: "0123456789abcdef0123456789abcdef01234567".into(),
            expires: 1_900_000_000,
            artifacts: vec![art.clone()],
        },
        artifact: Some(art),
        extensions: Vec::new(),
    }
}

#[test]
fn update_ui_renders_every_state_persists_later_disables_without_key_and_hides_over_lock() {
    use passgui::update::manifest::ArtifactKind;
    use passgui::update::package::Package;
    use passgui::update::state::UpdateState;
    use passgui::update::trust::UnavailableReason;
    use passgui::update::version::Version;
    use passgui::update::worker::{DownloadPurpose, InstallPhase, UpdateStatus};
    use std::path::PathBuf;

    // 1. Without a key, Check now and daily switch are disabled (even if config has daily=true).
    let mut no_key_state = AppState::demo(true);
    no_key_state.update.package = Package::AppImage;
    no_key_state.update.trust = Err(UnavailableReason::NoKey);
    no_key_state.update.status = UpdateStatus::Unavailable(UnavailableReason::NoKey);
    no_key_state.config.update_checks_daily = true;
    no_key_state.modal = Some(ModalState::Settings);
    let mut rt = runtime_sized(no_key_state, (1080.0, 2000.0));
    assert!(rt.find("settings-updates-card").is_some());
    assert!(
        rt.accessibility_json()
            .to_string()
            .contains("no update key"),
        "Settings must explain that this build has no update key"
    );
    tap(&mut rt, "settings-update-check-btn");
    assert!(matches!(
        rt.state.update.status,
        UpdateStatus::Unavailable(UnavailableReason::NoKey)
    ));
    tap(&mut rt, "settings-update-daily-btn");
    assert!(
        rt.state.config.update_checks_daily,
        "disabled daily switch must ignore clicks"
    );

    // 2. Every update state renders cleanly in Settings and in the Update modal.
    let avail = sample_available_update(ArtifactKind::AppImage, "passGUI-0.4.2-x86_64.AppImage");
    let states = [
        UpdateStatus::Unavailable(UnavailableReason::NoKey),
        UpdateStatus::Idle,
        UpdateStatus::Checking,
        UpdateStatus::UpToDate {
            checked_at_unix: 1_800_000_000,
        },
        UpdateStatus::Available(avail.clone()),
        UpdateStatus::Downloading {
            update: avail.clone(),
            purpose: DownloadPurpose::AppImage,
            downloaded: 4_000_000,
            total: 16_239_096,
        },
        UpdateStatus::Ready {
            update: avail.clone(),
            staged_path: PathBuf::from("/tmp/passGUI.AppImage.staged"),
        },
        UpdateStatus::Installing {
            update: avail.clone(),
            staged_path: PathBuf::from("/tmp/passGUI.AppImage.staged"),
            phase: InstallPhase::WaitingForIdle,
        },
        UpdateStatus::Failed {
            reason: "Network error".into(),
            available: Some(avail.clone()),
        },
    ];
    for st in states {
        let mut s = AppState::demo(true);
        s.update.package = Package::AppImage;
        s.update.status = st.clone();
        s.modal = Some(ModalState::Settings);
        let rt_s = runtime_sized(s, (1080.0, 2000.0));
        assert!(rt_s.find("settings-updates-card").is_some());

        let mut s2 = AppState::demo(true);
        s2.update.package = Package::AppImage;
        s2.update.status = st;
        s2.modal = Some(ModalState::Update);
        let rt_m = runtime_sized(s2, MIN_WINDOW);
        assert!(rt_m.find("update-modal").is_some());
    }

    // 3. Deb and Source dialogs render their package-specific handoff UI.
    {
        let mut s = AppState::demo(true);
        s.update.package = Package::Deb;
        s.update.status = UpdateStatus::Ready {
            update: sample_available_update(ArtifactKind::Deb, "passgui_0.4.2_amd64.deb"),
            staged_path: PathBuf::from(
                "/home/u/.local/share/passgui/updates/passgui_0.4.2_amd64.deb",
            ),
        };
        s.modal = Some(ModalState::Update);
        let rt_deb = runtime_sized(s, (1080.0, 800.0));
        assert!(rt_deb.find("update-deb-command").is_some());
        assert!(rt_deb.find("update-copy-apt-btn").is_some());

        let mut s_src = AppState::demo(true);
        s_src.update.package = Package::Source;
        let mut src_avail = avail.clone();
        src_avail.artifact = None;
        s_src.update.status = UpdateStatus::Available(src_avail);
        s_src.modal = Some(ModalState::Update);
        let rt_src = runtime_sized(s_src, (1080.0, 800.0));
        assert!(rt_src.find("update-source-commit").is_some());
        assert!(rt_src.find("update-copy-commit-btn").is_some());
    }

    // 4. Status bar button opens Update modal; Later persists to updates.json and hides badge,
    //    while Settings still offers View update…
    let cfg_dir = TempDir::new().unwrap();
    let mut s = AppState::demo(true);
    s.config_dir = Some(cfg_dir.path().to_path_buf());
    s.update.package = Package::AppImage;
    s.update.status = UpdateStatus::Available(avail.clone());
    let mut rt = runtime_sized(s, (1080.0, 800.0));
    assert!(rt.find("update-available-btn").is_some());
    tap(&mut rt, "update-available-btn");
    assert!(matches!(rt.state.modal, Some(ModalState::Update)));
    tap(&mut rt, "update-later-btn");
    assert!(rt.state.modal.is_none());
    assert!(
        rt.find("update-available-btn").is_none(),
        "Later must hide the status-bar badge for this version"
    );
    let persisted = UpdateState::load_from(&UpdateState::path_in(cfg_dir.path())).unwrap();
    assert_eq!(persisted.later_version, Some(Version::new(0, 4, 2)));

    // Settings still shows the available update even after Later.
    rt.state.modal = Some(ModalState::Settings);
    rt.set_viewport((1080.0, 2000.0), 1.0);
    rt.frame(2.0);
    assert!(rt.find("settings-update-open-btn").is_some());

    // 5. Nothing about updates shows over the lock screen.
    let mut locked = AppState::demo(true);
    locked.unlock.mode = UnlockMode::Passphrase;
    locked.lock = Some(LockScreen::new());
    locked.update.package = Package::AppImage;
    locked.update.status = UpdateStatus::Available(avail);
    locked.modal = Some(ModalState::Update);
    let rt_locked = runtime_sized(locked, (1080.0, 800.0));
    assert!(rt_locked.find("lock-screen").is_some());
    assert!(rt_locked.find("update-available-btn").is_none());
    assert!(rt_locked.find("update-modal").is_none());
}

#[test]
fn update_modal_install_button_works_at_min_window_and_hides_with_appimage_reason() {
    use passgui::update::fetch::Endpoint;
    use passgui::update::install::LaunchedAppImage;
    use passgui::update::manifest::ArtifactKind;
    use passgui::update::package::{APPIMAGE_MAGIC, Package};
    use passgui::update::worker::UpdateStatus;

    let dir = TempDir::new().unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let img_path = dir.path().join("passGUI.AppImage");
    let mut fake_img = vec![0x7f, b'E', b'L', b'F', 2, 1, 1, 0];
    fake_img.extend_from_slice(APPIMAGE_MAGIC);
    fake_img.extend_from_slice(b"fake-0.4.1");
    std::fs::write(&img_path, &fake_img).unwrap();

    let avail = sample_available_update(ArtifactKind::AppImage, "passGUI-0.4.2-x86_64.AppImage");

    // 1. Replaceable AppImage: update-install-btn renders inside MIN_WINDOW and tapping it
    //    moves the update state into Downloading (with install_after_download armed).
    let mut state = AppState::demo(true);
    state.update.package = Package::AppImage;
    state.update.endpoint = Ok(Endpoint::github());
    state.update.launched_appimage = Some(LaunchedAppImage::from_path(img_path).unwrap());
    state.update.appimage_reason = None;
    state.update.status = UpdateStatus::Available(avail.clone());
    state.modal = Some(ModalState::Update);

    let mut rt = runtime_sized(state, MIN_WINDOW);
    assert_inside(&rt, "update-modal", MIN_WINDOW.0, Some(MIN_WINDOW.1));
    assert_inside(&rt, "update-install-btn", MIN_WINDOW.0, Some(MIN_WINDOW.1));

    tap(&mut rt, "update-install-btn");
    assert!(
        matches!(
            rt.state.update.status,
            UpdateStatus::Downloading { .. } | UpdateStatus::Installing { .. }
        ),
        "tapping Install and quit should advance state to Downloading/Installing, got {:?}",
        rt.state.update.status
    );
    assert!(rt.state.update.install_after_download);

    // 2. Non-replaceable AppImage (appimage_reason set): update-install-btn must be absent.
    let mut blocked = AppState::demo(true);
    blocked.update.package = Package::AppImage;
    blocked.update.launched_appimage = None;
    blocked.update.appimage_reason = Some("$APPIMAGE is a symlink".into());
    blocked.update.status = UpdateStatus::Available(avail);
    blocked.modal = Some(ModalState::Update);

    let rt_blocked = runtime_sized(blocked, MIN_WINDOW);
    assert!(rt_blocked.find("update-modal").is_some());
    assert!(
        rt_blocked.find("update-install-btn").is_none(),
        "update-install-btn must be absent when appimage_reason is set"
    );
    assert!(
        rt_blocked
            .accessibility_json()
            .to_string()
            .contains("$APPIMAGE is a symlink")
    );
}
