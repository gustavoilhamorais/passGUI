#![forbid(unsafe_code)]

use passgui::app_state::{AppState, GeneratorMode, ModalState};
use passgui::config::ThemeMode;
use passgui::ui::splash::{self, SPLASH_SECS};
use passgui::ui::view;
use passgui::vault::PassBackend;
use rune::{Env, Runtime};
use std::io::Write;
use std::process::{Command, Stdio};
use tempfile::TempDir;

fn create_test_backend() -> (TempDir, PassBackend) {
    let root = TempDir::new().expect("tempdir");
    let gnupg = root.path().join("gnupg");
    let store = root.path().join("store");
    std::fs::create_dir_all(&gnupg).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&gnupg, std::fs::Permissions::from_mode(0o700)).unwrap();
    }

    let batch = "\
Key-Type: RSA
Key-Length: 2048
Name-Real: PassGUI UI Test
Name-Email: ui-test@example.invalid
Expire-Date: 0
%no-protection
%commit
";
    let mut child = Command::new("gpg")
        .env("GNUPGHOME", &gnupg)
        .args(["--batch", "--gen-key"])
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

/// In a window too short for the whole Settings card, the card still fits on screen (its body
/// scrolls) so the close and Done buttons stay reachable.
#[test]
fn settings_modal_fits_a_short_window() {
    const WIN_H: f32 = 480.0;
    let env = Env {
        system_dark: true,
        scale: 1.0,
    };
    let mut rt = Runtime::new(AppState::demo(true), view, (900.0, WIN_H), env);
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
    let state = AppState::new(backend.clone(), None);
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
