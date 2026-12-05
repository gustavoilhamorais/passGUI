#![forbid(unsafe_code)]

use passgui::app_state::{AppState, EditorModal, GeneratorModal, LockScreen, ModalState};
use passgui::config::AppConfig;
use passgui::tray::{build_tray_menu, start_tray};
use passgui::ui::icons::{export_hicolor_icons, export_macos_iconset, tray_icon};
use passgui::ui::{DEFAULT_WINDOW, MAX_WINDOW, MIN_WINDOW, on_key, poll, view};
use passgui::unlock::UnlockMode;
use passgui::vault::PassBackend;
use passgui::worker::VaultWorker;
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
    let worker = VaultWorker::spawn(backend.clone(), move || {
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
    let mut state = AppState::new(backend, Some(worker));
    state.splash = SHOW_SPLASH.load(Ordering::Relaxed);
    state
}

struct Cli {
    background: bool,
    store: Option<PathBuf>,
    export_icons: Option<PathBuf>,
    export_iconset: Option<PathBuf>,
}

fn parse_cli() -> Cli {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut background = false;
    let mut store: Option<PathBuf> = None;
    let mut export_icons: Option<PathBuf> = None;
    let mut export_iconset: Option<PathBuf> = None;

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
            "--help" | "-h" => {
                println!(
                    "passGUI — Ultra-lightweight native GUI for pass CLI\n\n\
                     USAGE:\n  passgui [OPTIONS]\n\n\
                     OPTIONS:\n  --background, --minimized   Start hidden in the tray (also a setting)\n  \
                     --store <PATH>              Override PASSWORD_STORE_DIR\n  \
                     --export-icons <DIR>        Export PNG/SVG hicolor icons for packaging\n  \
                     --export-iconset <DIR>      Export a macOS .iconset (for iconutil) for packaging\n  \
                     -h, --help                  Show this help message"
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
    }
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
    } = parse_cli();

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
    let backend = PassBackend::from_env(store_override);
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
                s.modal = Some(ModalState::Settings);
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
            ("editor", |s| {
                *s = AppState::demo(true);
                s.modal = Some(ModalState::Editor(Box::new(EditorModal::new_entry(Some(
                    "work",
                )))));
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

    let handle = app.handle();
    if let Ok(mut guard) = wake_slot.lock() {
        *guard = Some(handle.clone());
    }

    let initial_cfg = AppConfig::load();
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
    let wants_background = !headless && (start_background || initial_cfg.start_in_background);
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
    if let Ok(mut guard) = tray_slot.lock() {
        let _ = guard.take();
    }
}
