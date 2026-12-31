#![forbid(unsafe_code)]

use passgui::app_state::{AppState, EditorModal, GeneratorModal, LockScreen, ModalState};
use passgui::config::AppConfig;
use passgui::onboarding::{Onboarding, Origin, Step};
use passgui::orkestia::state::{OrkestiaDialog, OrkestiaForm, demo as orkestia_demo};
use passgui::setup::{InstallHint, KexAdvice, RemoteReport, SshClient, StoreInfo};
use passgui::tray::{build_tray_menu, start_tray};
use passgui::ui::icons::{export_hicolor_icons, export_macos_iconset, tray_icon};
use passgui::ui::{DEFAULT_WINDOW, MAX_WINDOW, MIN_WINDOW, on_key, poll, view};
use passgui::unlock::UnlockMode;
use passgui::vault::PassBackend;
use passgui::worker::{Backends, VaultWorker};
use rune::{App, AppSpec, Tx, WindowOptions};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

static STARTUP_BACKEND: OnceLock<PassBackend> = OnceLock::new();
static WAKE_SLOT: OnceLock<Arc<Mutex<Option<rune::AppHandle<AppState>>>>> = OnceLock::new();
/// Set before `App::run` (which calls `init_state`) when the launch opens the window.
static SHOW_SPLASH: AtomicBool = AtomicBool::new(false);

fn init_state() -> AppState {
    let backend = STARTUP_BACKEND
        .get()
        .cloned()
        .unwrap_or_else(|| PassBackend::from_env(None));
    let wake_handle = WAKE_SLOT.get_or_init(|| Arc::new(Mutex::new(None))).clone();
    let backends = Backends::new(backend.clone(), passgui::orkestia::KeyStore::System);
    let worker = VaultWorker::spawn(backends, move || {
        if let Ok(guard) = wake_handle.lock()
            && let Some(handle) = guard.as_ref()
        {
            let opener = handle.clone();
            handle.update(move |s, tx| {
                s.drain_worker(Some(tx));
                // A request found the key locked while the window may be hidden (a tray copy).
                if std::mem::take(&mut s.wants_window) {
                    opener.open();
                }
            });
        }
    });
    let mut state = AppState::new(backend, Some(worker), AppConfig::config_dir());
    state.splash = SHOW_SPLASH.load(Ordering::Relaxed);
    state
}

/// A demo onboarding at `step`, with a sample vault for the steps after the first.
fn onboarding_scene(s: &mut AppState, step: Step) {
    *s = AppState::demo(true);
    let mut ob = Onboarding::new(false);
    ob.step = step;
    ob.probed = true;
    ob.install = InstallHint {
        distro: "Pop!_OS 24.04 LTS".into(),
        command: Some("sudo apt install pass".into()),
    };
    ob.found = vec![StoreInfo {
        path: passgui::setup::default_store_dir(),
        exists: true,
        initialized: true,
        entries: 42,
        git: true,
        recipients: vec!["me@example.org".into()],
        missing_keys: Vec::new(),
    }];
    if matches!(step, Step::Git | Step::Done) {
        ob.origin = Some(Origin::Created);
        ob.fingerprint = Some("8F1D9C04B2E7A6153D0CE4A9F5B26E71C3A0D4B9".into());
        ob.store = Some(StoreInfo {
            path: passgui::setup::expand_home("~/Vaults/personal"),
            exists: true,
            initialized: true,
            entries: 0,
            git: step == Step::Done,
            recipients: vec!["me@example.org".into()],
            missing_keys: Vec::new(),
        });
    }
    s.onboarding = Some(Box::new(ob));
}

/// The remote step after a connection test that negotiated `kex`.
fn remote_scene(s: &mut AppState, kex: Option<&str>, advice: KexAdvice) {
    let Some(ob) = s.onboarding.as_deref_mut() else {
        return;
    };
    let url = "git@vault.example.org:me/pass.git";
    ob.remote_url = rune::TextEdit::new(url);
    ob.remote = Some(RemoteReport {
        target: passgui::setup::parse_ssh_url(url),
        client: SshClient {
            version: "OpenSSH_9.6p1 Ubuntu-3ubuntu13.5, OpenSSL 3.0.13 30 Jan 2024".into(),
            supports_mlkem: advice != KexAdvice::UpgradeClient,
            offers_mlkem: advice == KexAdvice::MlKem,
        },
        kex: kex.map(str::to_owned),
        advice: Some(advice),
        result: Ok(()),
    });
}

enum FlatpakCmd {
    Install(String),
    Uninstall(String),
}

struct Cli {
    background: bool,
    store: Option<PathBuf>,
    export_icons: Option<PathBuf>,
    export_iconset: Option<PathBuf>,
    /// `Some(true)` registers passGUI's browser extension host, `Some(false)` removes it.
    browser_hosts: Option<bool>,
    flatpak_host: Option<FlatpakCmd>,
    build_info: bool,
    verify_release: Option<PathBuf>,
}

fn parse_cli() -> Cli {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut background = false;
    let mut store: Option<PathBuf> = None;
    let mut export_icons: Option<PathBuf> = None;
    let mut export_iconset: Option<PathBuf> = None;
    let mut browser_hosts: Option<bool> = None;
    let mut flatpak_host: Option<FlatpakCmd> = None;
    let mut build_info = false;
    let mut verify_release: Option<PathBuf> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--background" | "--minimized" => background = true,
            "--store" => {
                if let Some(v) = args.get(i + 1) {
                    store = Some(PathBuf::from(v));
                    i += 1;
                }
            }
            "--export-icons" => {
                if let Some(v) = args.get(i + 1) {
                    export_icons = Some(PathBuf::from(v));
                    i += 1;
                }
            }
            "--export-iconset" => {
                if let Some(v) = args.get(i + 1) {
                    export_iconset = Some(PathBuf::from(v));
                    i += 1;
                }
            }
            "--install-browser-hosts" => browser_hosts = Some(true),
            "--uninstall-browser-hosts" => browser_hosts = Some(false),
            "--build-info" => build_info = true,
            "--verify-release" => {
                let Some(v) = args.get(i + 1).filter(|a| !a.starts_with('-')) else {
                    eprintln!("passgui: --verify-release needs a directory path");
                    std::process::exit(2);
                };
                verify_release = Some(PathBuf::from(v));
                i += 1;
            }
            "--install-flatpak-host" | "--uninstall-flatpak-host" => {
                let flag = args[i].as_str();
                let Some(v) = args.get(i + 1).filter(|a| !a.starts_with('-')) else {
                    eprintln!("passgui: {flag} needs an APP_ID");
                    std::process::exit(2);
                };
                flatpak_host = Some(if flag == "--install-flatpak-host" {
                    FlatpakCmd::Install(v.clone())
                } else {
                    FlatpakCmd::Uninstall(v.clone())
                });
                i += 1;
            }
            "--help" | "-h" => {
                println!(
                    "passGUI — Ultra-lightweight native GUI for pass CLI\n\n\
                     USAGE:\n  passgui [OPTIONS]\n\n\
                     OPTIONS:\n  --background, --minimized        Start hidden in the tray (also a setting)\n  \
                     --store <PATH>                   Override PASSWORD_STORE_DIR\n  \
                     --export-icons <DIR>             Export PNG/SVG hicolor icons for packaging\n  \
                     --export-iconset <DIR>           Export a macOS .iconset (for iconutil) for packaging\n  \
                     --install-browser-hosts          Let native Chrome, Chromium, Brave, Edge, Vivaldi and\n                                   \
                     Firefox start passGUI's extension host\n  \
                     --uninstall-browser-hosts        Undo --install-browser-hosts\n  \
                     --install-flatpak-host <APP_ID>  Install read-only Flatpak override and relay for one\n                                   \
                     supported Flatpak browser (e.g. com.google.Chrome)\n  \
                     --uninstall-flatpak-host <APP_ID>\n                                   \
                     Surgically undo --install-flatpak-host\n  \
                     --build-info                     Print build and package identity as JSON\n  \
                     --verify-release <DIR>           Verify update.json, update.json.sig, and artifacts in DIR\n  \
                     -h, --help                       Show this help message"
                );
                std::process::exit(0);
            }
            _ => {}
        }
        i += 1;
    }
    Cli {
        background,
        store,
        export_icons,
        export_iconset,
        browser_hosts,
        flatpak_host,
        build_info,
        verify_release,
    }
}

/// `--install-browser-hosts` / `--uninstall-browser-hosts`.
fn browser_hosts_cli(install: bool) -> i32 {
    use passgui::browser::hosts;
    let Some(home) = hosts::home_dir() else {
        eprintln!("passgui: $HOME isn't set");
        return 1;
    };
    let result = if install {
        hosts::host_binary(&home)
            .and_then(|host| hosts::install(&home, &host).map(|names| (names, Some(host))))
    } else {
        hosts::uninstall(&home).map(|names| (names, None))
    };
    match result {
        Ok((names, Some(host))) => {
            println!(
                "passGUI's extension host ({}) is registered with: {}",
                host.display(),
                names.join(", ")
            );
            0
        }
        Ok((names, None)) if names.is_empty() => {
            println!("passGUI's extension host wasn't registered with any browser.");
            0
        }
        Ok((names, None)) => {
            println!(
                "Removed passGUI's extension host from: {}",
                names.join(", ")
            );
            0
        }
        Err(e) => {
            eprintln!("passgui: {e}");
            1
        }
    }
}

/// `--install-flatpak-host <APP_ID>` / `--uninstall-flatpak-host <APP_ID>`.
fn flatpak_host_cli(cmd: &FlatpakCmd) -> i32 {
    use passgui::browser::{flatpak, hosts};
    let Some(home) = hosts::home_dir() else {
        eprintln!("passgui: $HOME isn't set");
        return 1;
    };
    match cmd {
        FlatpakCmd::Install(app_id) => match flatpak::install_flatpak(&home, app_id, None) {
            Ok(outcome) if outcome.used_proxy => {
                println!(
                    "Enabled passGUI integration for {} ({}) via Firefox's native messaging proxy.",
                    outcome.browser.name, outcome.browser.app_id
                );
                0
            }
            Ok(outcome) => {
                println!(
                    "Enabled passGUI integration for {} ({}). Start passGUI and restart the browser to connect.",
                    outcome.browser.name, outcome.browser.app_id
                );
                0
            }
            Err(e) => {
                eprintln!("passgui: {e}");
                1
            }
        },
        FlatpakCmd::Uninstall(app_id) => match flatpak::uninstall_flatpak(&home, app_id) {
            Ok(browser) => {
                println!(
                    "Removed passGUI integration from {} ({}).",
                    browser.name, browser.app_id
                );
                0
            }
            Err(e) => {
                eprintln!("passgui: {e}");
                1
            }
        },
    }
}

/// Another passGUI already answers on the socket: show its window (unless this launch asked to
/// start hidden) and leave it at that.
fn hand_over_to_running_instance(background: bool) -> bool {
    let kind = if background { "status" } else { "show" };
    passgui::browser::ipc::request(
        &passgui::browser::ipc::socket_path(),
        &serde_json::json!({ "id": 0, "type": kind }),
        Duration::from_secs(3),
    )
    .is_some()
}

fn is_headless_invocation() -> bool {
    std::env::args().any(|a| {
        matches!(
            a.as_str(),
            "--snap"
                | "--tree"
                | "--script"
                | "--list-scenes"
                | "--list-windows"
                | "--trace"
                | "--strip"
                | "--video"
                | "--html"
                | "--desktop"
        )
    })
}

fn on_close(s: &mut AppState, tx: &mut Tx) {
    s.cancel_update_before_lock();
    if s.config.lock_on_close {
        s.lock_vault(Some(tx));
    }
}

fn main() {
    let Cli {
        background: start_background,
        store: store_override,
        export_icons: export_icons_dir,
        export_iconset: export_iconset_dir,
        browser_hosts,
        flatpak_host,
        build_info,
        verify_release,
    } = parse_cli();

    if build_info {
        let info = passgui::update::package::build_info();
        println!(
            "{}",
            serde_json::to_string_pretty(&info).expect("serialize build info")
        );
        return;
    }

    if let Some(dir) = verify_release {
        let trust = match passgui::update::trust::Trust::active() {
            Ok(t) => t,
            Err(reason) => {
                eprintln!("passgui: {reason}");
                std::process::exit(1);
            }
        };
        let now = passgui::update::worker::now_unix();
        match passgui::update::manifest::verify_release_dir(&dir, &trust, now) {
            Ok(m) => {
                println!(
                    "Verified passGUI {} ({} artifact(s), key {}, expires {})",
                    m.version,
                    m.artifacts.len(),
                    trust.fingerprint(),
                    m.expires
                );
                return;
            }
            Err(e) => {
                eprintln!("passgui: release verification failed: {e}");
                std::process::exit(1);
            }
        }
    }

    #[cfg(feature = "update-test")]
    if std::env::var_os("PASSGUI_SILENCE_TEST_MARKER").is_none() {
        eprintln!("passgui: {}", passgui::update::package::TEST_MARKER);
    }

    if let Some(install) = browser_hosts {
        std::process::exit(browser_hosts_cli(install));
    }

    if let Some(cmd) = flatpak_host {
        std::process::exit(flatpak_host_cli(&cmd));
    }

    if let Some(dir) = export_iconset_dir {
        if let Err(err) = export_macos_iconset(&dir) {
            eprintln!("passgui: failed to export iconset: {err}");
            std::process::exit(1);
        }
        return;
    }

    if let Some(dir) = export_icons_dir {
        if let Err(err) = export_hicolor_icons(&dir) {
            eprintln!("passgui: failed to export icons: {err}");
            std::process::exit(1);
        }
        return;
    }

    // Match the `.desktop` file name so the compositor shows passGUI's icon for its windows.
    rune::set_app_id("passgui");

    let headless = is_headless_invocation();
    if !headless && hand_over_to_running_instance(start_background) {
        eprintln!("passgui: already running");
        return;
    }
    let initial_cfg = AppConfig::load();
    let backend = PassBackend::from_env(
        store_override.or_else(|| initial_cfg.store_dir.as_ref().map(PathBuf::from)),
    );
    let _ = STARTUP_BACKEND.set(backend.clone());
    let wake_slot = WAKE_SLOT.get_or_init(|| Arc::new(Mutex::new(None))).clone();

    let mut app = App::new(AppSpec::<AppState> {
        scenes: &[
            ("demo-dark", |s| *s = AppState::demo(true)),
            ("demo-light", |s| *s = AppState::demo(false)),
            ("empty", |s| {
                *s = AppState::demo(true);
                s.selected_path = None;
                s.active_entry = None;
            }),
            ("locked", |s| {
                *s = AppState::demo(true);
                s.active_entry = None;
            }),
            ("delete", |s| {
                *s = AppState::demo(true);
                s.modal = Some(ModalState::ConfirmDelete {
                    path: "work/acme-cloud".into(),
                });
            }),
            ("generator", |s| {
                *s = AppState::demo(true);
                let gm = GeneratorModal::new(
                    s.config.password_defaults.clone(),
                    s.config.passphrase_defaults.clone(),
                );
                s.modal = Some(ModalState::Generator(gm));
            }),
            ("settings", |s| {
                *s = AppState::demo(true);
                s.browser_setup = passgui::browser::hosts::Setup {
                    detected: vec!["Google Chrome", "Firefox"],
                    registered: vec!["Firefox"],
                    host_installed: true,
                    flatpak: Vec::new(),
                    relay_installed: true,
                };
                s.modal = Some(ModalState::Settings);
            }),
            ("passkey-entry", |s| {
                *s = AppState::demo(true);
                s.active_entry = Some(passgui::pass_format::ParsedEntry::parse(
                    AppState::DEMO_PASSKEY_ENTRY,
                ));
            }),
            ("passkey-signin", |s| {
                *s = AppState::demo(true);
                s.passkey_prompt = Some(passgui::browser::requests::PasskeyPrompt::demo_sign_in());
            }),
            ("passkey-create", |s| {
                *s = AppState::demo(true);
                s.passkey_prompt = Some(passgui::browser::requests::PasskeyPrompt::demo_create());
            }),
            ("import-passkeys", |s| {
                *s = AppState::demo(true);
                s.modal = Some(ModalState::ImportPasskeys(Box::new(
                    passgui::transfer::ImportPreview::demo(),
                )));
            }),
            ("export-passkeys", |s| {
                *s = AppState::demo(true);
                // The demo login's passkey, as the site index knows it.
                let dir = PathBuf::from("/demo/.password-store");
                let entry = passgui::pass_format::ParsedEntry::parse(AppState::DEMO_PASSKEY_ENTRY);
                s.site_index
                    .store_mut(&dir)
                    .record("work/acme-cloud", 0, &entry);
                s.store_dir = Some(dir);
                s.modal = Some(ModalState::ExportPasskeys { single: None });
            }),
            ("splash", |s| {
                *s = AppState::demo(true);
                s.splash = true;
            }),
            ("lock", |s| {
                *s = AppState::demo(true);
                s.unlock.mode = UnlockMode::Passphrase;
                s.active_entry = None;
                s.lock = Some(LockScreen::new());
            }),
            ("lock-wrong", |s| {
                *s = AppState::demo(true);
                s.unlock.mode = UnlockMode::Passphrase;
                s.active_entry = None;
                let mut lock = LockScreen::new();
                lock.failures = 1;
                s.lock = Some(lock);
            }),
            ("lock-opening", |s| {
                *s = AppState::demo(true);
                s.unlock.mode = UnlockMode::Passphrase;
                let mut lock = LockScreen::new();
                lock.opening = true;
                s.lock = Some(lock);
            }),
            ("keyring", |s| {
                *s = AppState::demo(true);
                s.unlock.mode = UnlockMode::Keyring;
                s.open_keyring_modal();
            }),
            ("keyring-sidebar", |s| {
                *s = AppState::demo(true);
                s.unlock.mode = UnlockMode::Keyring;
            }),
            ("drawer", |s| {
                *s = AppState::demo(true);
                s.selected_path = None;
                s.active_entry = None;
                s.sidebar_open = true;
            }),
            ("onboarding", |s| onboarding_scene(s, Step::Welcome)),
            ("onboarding-install", |s| onboarding_scene(s, Step::Install)),
            ("onboarding-local", |s| onboarding_scene(s, Step::Local)),
            ("onboarding-remote", |s| onboarding_scene(s, Step::Remote)),
            ("onboarding-remote-kex", |s| {
                onboarding_scene(s, Step::Remote);
                remote_scene(
                    s,
                    Some("sntrup761x25519-sha512@openssh.com"),
                    KexAdvice::UpgradeClient,
                );
            }),
            ("onboarding-remote-mlkem", |s| {
                onboarding_scene(s, Step::Remote);
                remote_scene(s, Some(passgui::setup::MLKEM_KEX), KexAdvice::MlKem);
            }),
            ("onboarding-create", |s| onboarding_scene(s, Step::Create)),
            ("onboarding-create-pass", |s| {
                onboarding_scene(s, Step::Create);
                if let Some(ob) = s.onboarding.as_deref_mut() {
                    ob.email = rune::TextEdit::new("me@example.org");
                    ob.passphrase = rune::TextEdit::new("correct horse battery").secure();
                    ob.confirm = rune::TextEdit::new("correct horse").secure();
                }
            }),
            ("onboarding-git", |s| onboarding_scene(s, Step::Git)),
            ("onboarding-done", |s| onboarding_scene(s, Step::Done)),
            ("orkestia-connect", |s| {
                *s = AppState::demo(true);
                s.config.orkestia = None;
                s.orkestia.form = OrkestiaForm::for_connection(&orkestia_demo::connection());
                s.orkestia.form.key = rune::TextEdit::new("ork_demo_not_a_real_key").secure();
                s.orkestia.form.report = Some(orkestia_demo::report());
                s.modal = Some(ModalState::Orkestia(Box::new(OrkestiaDialog::Connect)));
            }),
            ("orkestia-settings", |s| {
                *s = AppState::demo(true);
                orkestia_demo::open_vault(s);
                s.modal = Some(ModalState::Settings);
            }),
            ("orkestia-vault", |s| {
                *s = AppState::demo(true);
                orkestia_demo::open_vault(s);
            }),
            ("orkestia-folder", |s| {
                *s = AppState::demo(true);
                orkestia_demo::open_vault(s);
                s.orkestia_show_folder(Some("team".into()));
            }),
            ("orkestia-unused", |s| {
                *s = AppState::demo(true);
                orkestia_demo::open_unused(s);
            }),
            ("orkestia-allow-use", |s| {
                *s = AppState::demo(true);
                orkestia_demo::allow_use(s, false);
            }),
            ("orkestia-review", |s| {
                *s = AppState::demo(true);
                orkestia_demo::allow_use(s, true);
            }),
            ("orkestia-new-secret", |s| {
                *s = AppState::demo(true);
                orkestia_demo::open_vault(s);
                s.orkestia_new_secret();
            }),
            ("orkestia-rotate", |s| {
                *s = AppState::demo(true);
                orkestia_demo::open_vault(s);
                s.orkestia_rotate();
            }),
            ("orkestia-delete", |s| {
                *s = AppState::demo(true);
                orkestia_demo::open_vault(s);
                s.orkestia_ask_delete();
            }),
            ("onboarding-orkestia", |s| {
                onboarding_scene(s, Step::Orkestia);
                s.orkestia.form = OrkestiaForm::for_connection(&orkestia_demo::connection());
            }),
            ("editor", |s| {
                *s = AppState::demo(true);
                s.modal = Some(ModalState::Editor(Box::new(EditorModal::new_entry(Some(
                    "work",
                )))));
            }),
            ("update-available", |s| {
                *s = AppState::demo(true);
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
                s.update.launched_appimage =
                    Some(passgui::update::install::LaunchedAppImage::demo());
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
        ],
        on_key: Some(on_key),
        poll: Some(poll),
        min_size: Some(MIN_WINDOW),
        ..AppSpec::new("passGUI", DEFAULT_WINDOW, init_state, view)
    })
    // Resizable between the two limits, never maximized (`ui::poll` undoes a maximize).
    .window_options(WindowOptions {
        min_size: Some(MIN_WINDOW),
        max_size: Some(MAX_WINDOW),
        ..Default::default()
    })
    .keep_running()
    .release_gpu_when_closed()
    .on_close(on_close);
    // While a site waits on a passkey prompt (or on the lock screen before it), the window floats
    // over the browser: macOS won't let passGUI take the focus from it.
    #[cfg(target_os = "macos")]
    {
        let mut floating = false;
        app = app.on_frame_drawn(move |rt| {
            let waiting = rt.state.passkey_prompt.is_some();
            if waiting != floating && passgui_touchid::front::float_windows(waiting) {
                floating = waiting;
            }
        });
    }

    let handle = app.handle();
    if let Ok(mut guard) = wake_slot.lock() {
        *guard = Some(handle.clone());
    }

    // The browser extension's requests (through passgui-native-host), and later launches.
    let socket = passgui::browser::ipc::socket_path();
    let serving = !headless
        && match passgui::browser::ipc::listen(&socket) {
            Ok(listener) => {
                let ipc_handle = handle.clone();
                passgui::browser::ipc::serve(listener, move |envelope, out| {
                    let opener = ipc_handle.clone();
                    ipc_handle.update(move |s, tx| {
                        s.handle_browser_request_with_tx(envelope, out, Some(tx));
                        if std::mem::take(&mut s.wants_window) {
                            opener.open();
                        }
                    });
                });
                true
            }
            Err(e) => {
                eprintln!(
                    "passgui: no browser integration ({}: {e})",
                    socket.display()
                );
                false
            }
        };

    let tray_slot: Arc<Mutex<Option<rune::Tray>>> = Arc::new(Mutex::new(None));
    // Whether a tray icon will exist to bring the window back.
    let has_tray = if headless {
        false
    } else if cfg!(target_os = "macos") {
        // `NSStatusItem` needs AppKit's window-server connection, which exists only once the
        // event loop runs: creating it before `app.run()` aborts in `CGSConnectionByID`. So
        // create it from an `update` closure, which runs on the main thread inside the loop.
        // The macOS menu bar always hosts status items, so the tray is known to be there.
        let has_git = backend.git_status().is_repo;
        let recent = initial_cfg.recent_entries.clone();
        let tray_handle = handle.clone();
        let slot = tray_slot.clone();
        handle.update(move |_, _| {
            let tray = start_tray(tray_handle, &recent, has_git);
            if let Ok(mut guard) = slot.lock() {
                *guard = tray;
            }
        });
        true
    } else {
        let has_git = backend.git_status().is_repo;
        let tray = start_tray(handle.clone(), &initial_cfg.recent_entries, has_git);
        let has_tray = tray.is_some();
        if let Ok(mut guard) = tray_slot.lock() {
            *guard = tray;
        }
        has_tray
    };

    // Starting hidden needs the tray icon to bring the window back; without one, open it.
    // A store that still needs setting up opens the window: the onboarding is in it.
    let wants_background = !headless
        && (start_background || initial_cfg.start_in_background)
        && !passgui::onboarding::needed(&backend);
    let start_hidden = wants_background && has_tray;
    if start_hidden {
        app = app.windowless();
    } else if wants_background {
        eprintln!("passgui: no system tray, so opening the window instead of starting hidden");
    }
    SHOW_SPLASH.store(!headless && !start_hidden, Ordering::Relaxed);

    // Low-power 1s timer thread that only triggers a UI update when TOTP / clipboard / auto-lock needs it,
    // and keeps the topbar tray icon badge + menu in sync with recent entries and clipboard state.
    let stop_flag = Arc::new(AtomicBool::new(false));
    if !headless {
        let stop_timer = stop_flag.clone();
        let timer_handle = handle.clone();
        let tray_for_timer = tray_slot.clone();
        let last_tray_state = Arc::new(Mutex::new((Vec::<String>::new(), false, false)));
        std::thread::Builder::new()
            .name("passgui-tick".into())
            .spawn(move || {
                while !stop_timer.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_secs(1));
                    if stop_timer.load(Ordering::Relaxed) {
                        break;
                    }
                    let tray_ref = tray_for_timer.clone();
                    let last_ref = last_tray_state.clone();
                    timer_handle.update(move |s, tx| {
                        let _ = s.drain_worker(Some(tx));
                        if serving && !s.update.launch_confirmed {
                            s.confirm_update_launch();
                        }
                        if s.needs_periodic_tick() {
                            s.tick(tx);
                        }
                        let active_clip = s.clipboard_remaining_secs().is_some();
                        let current = (
                            s.config.recent_entries.clone(),
                            s.git_status.is_repo,
                            active_clip,
                        );
                        if let Ok(mut prev) = last_ref.lock()
                            && *prev != current
                        {
                            if let Ok(guard) = tray_ref.lock()
                                && let Some(tray) = guard.as_ref()
                            {
                                if prev.0 != current.0 || prev.1 != current.1 {
                                    tray.set_menu(build_tray_menu(&current.0, current.1));
                                }
                                if prev.2 != current.2 {
                                    let _ = tray.set_icon(tray_icon(current.2));
                                    tray.set_tooltip(if current.2 {
                                        "passGUI — Secret in clipboard (auto-clearing)"
                                    } else {
                                        "passGUI — Click to open"
                                    });
                                }
                            }
                            *prev = current;
                        }
                    });
                }
            })
            .ok();
    }

    app.run();
    stop_flag.store(true, Ordering::Relaxed);
    if serving {
        let _ = std::fs::remove_file(&socket);
    }
    if let Ok(mut guard) = tray_slot.lock() {
        let _ = guard.take();
    }
}
