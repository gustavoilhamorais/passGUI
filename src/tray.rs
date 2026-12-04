use crate::app_state::{AppState, ModalState};
use crate::generator::generate_password;
use crate::ui::icons::tray_icon;
use crate::worker::WorkerRequest;
use rune::{AppHandle, Tray, TrayEvent, TrayItem, TraySpec};

pub fn build_tray_menu(recent: &[String], has_git: bool) -> Vec<TrayItem> {
    let mut items = vec![
        TrayItem::action("open", "Open passGUI"),
        TrayItem::action("search", "Quick Search"),
        TrayItem::action("generate", "Generate & Copy Password"),
        TrayItem::Separator,
    ];

    if !recent.is_empty() {
        for (idx, path) in recent.iter().take(5).enumerate() {
            items.push(TrayItem::action(
                format!("recent:{idx}"),
                format!("Copy: {path}"),
            ));
        }
        items.push(TrayItem::Separator);
    }

    items.push(TrayItem::action("clear_clip", "Clear Clipboard"));
    items.push(TrayItem::action("lock", "Lock Vault (Clear GPG Cache)"));
    items.push(TrayItem::action("sync", "Sync Vault (pass git pull)").enabled(has_git));
    items.push(TrayItem::action("settings", "Settings..."));
    items.push(TrayItem::Separator);
    items.push(TrayItem::action("quit", "Quit passGUI"));
    items
}

pub fn start_tray(app_handle: AppHandle<AppState>, recent: &[String], has_git: bool) -> Option<Tray> {
    let spec = TraySpec::new("io.github.passgui", "passGUI", tray_icon(false))
        .tooltip("passGUI — Click to open")
        .menu(build_tray_menu(recent, has_git));

    match Tray::new(spec, move |event| match event {
        TrayEvent::Activate { token } => {
            if let Some(tok) = token {
                app_handle.activate(tok);
            } else {
                app_handle.open();
            }
        }
        TrayEvent::Menu(id) => match id.as_str() {
            "open" => app_handle.open(),
            "search" => {
                app_handle.open();
                app_handle.update(|s, tx| {
                    s.modal = None;
                    tx.focus("search-input", true);
                });
            }
            "generate" => {
                app_handle.update(|s, tx| {
                    let pw = generate_password(&s.config.password_defaults);
                    s.copy_secret_text(tx, pw.as_str(), "Generated password copied");
                });
            }
            "clear_clip" => {
                app_handle.update(|s, tx| s.clear_clipboard(tx));
            }
            "lock" => {
                app_handle.update(|s, tx| s.lock_vault(Some(tx)));
            }
            "sync" => {
                app_handle.update(|s, _| s.request(WorkerRequest::GitPull));
            }
            "settings" => {
                app_handle.open();
                app_handle.update(|s, _| s.modal = Some(ModalState::Settings));
            }
            "quit" => app_handle.quit(),
            other => {
                if let Some(idx_str) = other.strip_prefix("recent:")
                    && let Ok(idx) = idx_str.parse::<usize>()
                {
                    let opener = app_handle.clone();
                    app_handle.update(move |s, _| {
                        if let Some(path) = s.config.recent_entries.get(idx).cloned() {
                            s.request_decrypt(WorkerRequest::QuickCopyPassword { path });
                        }
                        // Locked: the copy waits for the lock screen, which has to be seen.
                        if std::mem::take(&mut s.wants_window) {
                            opener.open();
                        }
                    });
                }
            }
        },
        _ => {}
    }) {
        Ok(tray) => Some(tray),
        Err(err) => {
            eprintln!("passgui: system tray unavailable: {err}");
            None
        }
    }
}
