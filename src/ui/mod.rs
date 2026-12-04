pub mod detail_pane;
pub mod glyphs;
pub mod icons;
pub mod kit;
pub mod list_pane;
pub mod lock;
pub mod modals;
pub mod sidebar;
pub mod splash;
pub mod theme;

use crate::app_state::{AppState, EditorModal, GeneratorModal, ModalState};
use crate::ui::theme::{Palette, font};
use crate::vault::filter_and_sort_entries;
use crate::worker::WorkerRequest;
use rune::{Cursor, Cx, El, Key, KeyEvent, Tx, col, el, icon, row, text};

pub fn view(s: &AppState, cx: &mut Cx<AppState>) -> El {
    let p = Palette::for_dark(s.is_dark(cx.system_dark()));
    cx.focus_ring(2.0, 2.0, p.accent);

    // Filter once per build: the list renders these rows and the status bar counts them.
    let live = if s.deep_search_active {
        Vec::new()
    } else {
        filter_and_sort_entries(
            &s.entries,
            s.selected_folder.as_deref(),
            &s.search.text,
            s.sort_mode,
        )
    };
    let shown = if s.deep_search_active {
        s.deep_search_results.len()
    } else {
        live.len()
    };

    let mut root = col().key("root").w_full().h_full().fill(p.bg);

    // While locked nothing of the vault is built, so nothing of it reaches the screen or the
    // accessibility tree. It comes back under the lock screen as that opens.
    let locked = s.is_locked();
    if !locked {
        let main_panes = row()
            .key("main-panes")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(sidebar::sidebar(s, p))
            .child(list_pane::list_pane(s, p, &live))
            .child(detail_pane::detail_pane(s, p));
        root = root.child(main_panes).child(status_bar(s, shown, p));
        if let Some(toast) = toast_layer(s, p) {
            root = root.child(toast);
        }
        if let Some(overlay) = modals::modal_overlay(s, p, cx.window_size().1) {
            root = root.child(overlay);
        }
    }
    let mut splash = splash::splash_layer(s, p);
    if let Some(mut lock) = lock::lock_layer(s, p) {
        // The lock screen makes everything outside it inert, so a launch splash over it goes
        // inside it to stay skippable, and fades out onto the lock screen it matches.
        if let Some(splash) = splash.take() {
            lock = lock.child(splash);
        }
        root = root.child(lock);
    }
    if locked && let Some(toast) = toast_layer(s, p) {
        root = root.child(toast);
    }
    if let Some(splash) = splash {
        root = root.child(splash);
    }

    root
}

/// A floating confirmation pill above the status bar; input passes through it.
fn toast_layer(s: &AppState, p: Palette) -> Option<El> {
    let toast = s.toast.as_ref()?;
    let (glyph, fg) = if toast.is_error {
        (&glyphs::ALERT, p.danger)
    } else {
        (&glyphs::CHECK, p.success)
    };
    Some(
        col()
            .key("toast-layer")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .justify_end()
            .items_center()
            .pb(44.0)
            .inert()
            .child(
                row()
                    .key("status-toast")
                    .role("status")
                    .label(toast.message.clone())
                    .h(36.0)
                    .pl(10.0)
                    .pr(14.0)
                    .gap(8.0)
                    .center_y()
                    .radius(18.0)
                    .fill(p.modal_bg)
                    .border(1.0, p.border)
                    .shadow(8.0, 24.0, p.shadow)
                    .child(
                        el().size(20.0, 20.0)
                            .radius(10.0)
                            .center()
                            .fill(fg.alpha(0.16))
                            .child(icon(glyph, 13.0).color(fg)),
                    )
                    .child(text(toast.message.clone()).font(font::LABEL).color(p.text)),
            ),
    )
}

fn status_bar(s: &AppState, shown: usize, p: Palette) -> El {
    let left = row()
        .grow(1.0)
        .min_w(0.0)
        .gap(7.0)
        .center_y()
        .child(icon(&glyphs::FOLDER, 13.0).color(p.text_faint))
        .child(
            text(s.store_dir_display.clone())
                .key("status-summary")
                .font(font::CAPTION)
                .color(p.text_muted)
                .truncate(),
        )
        .child(text("·").font(font::CAPTION).color(p.text_faint))
        .child(
            text(format!("{shown} of {} shown", s.entries.len()))
                .font(font::COUNT)
                .color(p.text_muted),
        );

    let mut right = row().gap(8.0).center_y();
    if let Some(rem) = s.clipboard_remaining_secs() {
        right = right.child(
            row()
                .key("clipboard-countdown")
                .h(22.0)
                .pl(8.0)
                .pr(3.0)
                .gap(6.0)
                .center_y()
                .radius(11.0)
                .fill(p.accent_soft)
                .child(icon(&glyphs::CLIPBOARD, 13.0).color(p.accent_fg))
                .child(
                    text(format!("Clipboard clears in {rem}s"))
                        .font(font::COUNT)
                        .color(p.text),
                )
                .child(
                    row()
                        .key("clear-clipboard-btn")
                        .role("button")
                        .label("Clear Clipboard")
                        .h(18.0)
                        .px(8.0)
                        .center()
                        .radius(9.0)
                        .fill(p.accent)
                        .hover_fill(p.accent_hover)
                        .cursor(Cursor::Pointer)
                        .on_press_tx(|s: &mut AppState, tx| s.clear_clipboard(tx))
                        .child(
                            text("Clear now")
                                .font(font::CAPTION_STRONG)
                                .color(p.accent_text),
                        ),
                ),
        );
    } else {
        right = right
            .child(el().size(6.0, 6.0).radius(3.0).fill(p.success))
            .child(
                text("No secrets on clipboard")
                    .font(font::CAPTION)
                    .color(p.text_faint),
            );
    }

    row()
        .key("status-bar")
        .w_full()
        .h(30.0)
        .px(12.0)
        .gap(12.0)
        .center_y()
        .fill(p.status_bar)
        .border_sides([1.0, 0.0, 0.0, 0.0], p.border_subtle)
        .child(left)
        .child(right)
}

/// `AppSpec::poll`: the splash's and the lock screen's timers.
pub fn poll(s: &mut AppState, t: f64, tx: &mut Tx) -> bool {
    let splash = splash::poll(s, t, tx);
    let lock = lock::poll(s, t, tx);
    splash || lock
}

pub fn on_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    s.touch();
    if s.lock.is_some() {
        // Only leaving works on the lock screen; everything else needs the vault.
        return match ev.key {
            Key::Command('w') | Key::Command('q') => close_or_quit(s, ev, tx),
            _ => false,
        };
    }
    match ev.key {
        Key::Escape if s.modal.is_some() => {
            s.modal = None;
            true
        }
        Key::Command('k') | Key::Command('f') => {
            tx.focus("search-input", true);
            true
        }
        Key::Command('n') => {
            let modal = EditorModal::new_entry(s.selected_folder.as_deref());
            s.modal = Some(ModalState::Editor(Box::new(modal)));
            true
        }
        Key::Command('g') => {
            let gm = GeneratorModal::new(
                s.config.password_defaults.clone(),
                s.config.passphrase_defaults.clone(),
            );
            s.modal = Some(ModalState::Generator(gm));
            true
        }
        Key::Command('l') => {
            s.lock_vault(Some(tx));
            true
        }
        Key::Command('r') => {
            s.request(WorkerRequest::RefreshVault);
            s.set_toast("Vault refreshed", false);
            true
        }
        Key::Command(',') => {
            s.modal = Some(ModalState::Settings);
            true
        }
        Key::Command('w') | Key::Command('q') => close_or_quit(s, ev, tx),
        _ => false,
    }
}

fn close_or_quit(s: &AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if matches!(ev.key, Key::Command('w')) && s.config.close_to_tray {
        tx.close_window();
    } else {
        tx.quit();
    }
    true
}
