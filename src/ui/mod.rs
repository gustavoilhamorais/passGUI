pub mod detail_pane;
pub mod glyphs;
pub mod icons;
pub mod illustrations;
pub mod kit;
pub mod list_pane;
pub mod lock;
pub mod modals;
pub mod onboarding;
pub mod orkestia;
pub mod sidebar;
pub mod splash;
pub mod theme;

use crate::app_state::{AppState, EditorModal, GeneratorModal, ModalState};
use crate::ui::theme::{Palette, font};
use crate::vault::filter_and_sort_entries;
use crate::worker::WorkerRequest;
use rune::{Cursor, Cx, El, Key, KeyEvent, Tx, col, el, icon, row, text};

/// The window opens at this size, in points.
pub const DEFAULT_WINDOW: (f32, f32) = (1160.0, 720.0);
/// The smallest window: the narrow layout's single pane, a modal, or the lock screen still fit.
pub const MIN_WINDOW: (f32, f32) = (480.0, 440.0);
/// The largest window: past it the panes only gain empty space.
pub const MAX_WINDOW: (f32, f32) = (1600.0, 1200.0);

/// How the panes share the window's width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// Sidebar, list and entry side by side.
    Wide,
    /// List and entry; the sidebar slides in over them.
    Compact,
    /// One pane at a time: the list, or the open entry with a way back to it.
    Narrow,
}

impl Layout {
    /// The narrowest window that keeps the sidebar docked.
    pub const WIDE_MIN_W: f32 = 960.0;
    /// The narrowest window that shows the list and the entry side by side.
    pub const COMPACT_MIN_W: f32 = 680.0;

    pub fn for_width(w: f32) -> Self {
        if w >= Self::WIDE_MIN_W {
            Layout::Wide
        } else if w >= Self::COMPACT_MIN_W {
            Layout::Compact
        } else {
            Layout::Narrow
        }
    }

    /// The list pane's width in a window `window_w` wide; `None` when it fills the window.
    pub fn list_width(self, window_w: f32) -> Option<f32> {
        match self {
            Layout::Wide => Some((window_w * 0.28).clamp(300.0, 380.0)),
            Layout::Compact => Some((window_w * 0.42).clamp(280.0, 330.0)),
            Layout::Narrow => None,
        }
    }
}

pub fn view(s: &AppState, cx: &mut Cx<AppState>) -> El {
    let p = Palette::for_dark(s.is_dark(cx.system_dark()));
    cx.focus_ring(2.0, 2.0, p.accent);
    let (window_w, window_h) = cx.window_size();
    let layout = Layout::for_width(window_w);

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
    // accessibility tree. It comes back under the lock screen as that opens. The onboarding
    // covers the window the same way.
    let locked = s.is_locked() && s.lock_covers();
    let onboarding = onboarding::onboarding_layer(s, p, (window_w, window_h));
    if !locked && onboarding.is_none() {
        let orkestia = s.is_orkestia();
        let mut main_panes = row().key("main-panes").w_full().grow(1.0).min_h(0.0);
        if layout == Layout::Wide {
            main_panes = main_panes.child(sidebar::sidebar(s, p));
        }
        // The narrow layout shows the open entry in place of the list.
        let selected = if orkestia {
            s.orkestia.selected.is_some()
        } else {
            s.selected_path.is_some()
        };
        if layout != Layout::Narrow || !selected {
            main_panes = main_panes.child(if orkestia {
                orkestia::list_pane(s, p, layout, window_w)
            } else {
                list_pane::list_pane(s, p, &live, layout, window_w)
            });
        }
        if layout != Layout::Narrow || selected {
            main_panes = main_panes.child(if orkestia {
                orkestia::detail_pane(s, p, layout)
            } else {
                detail_pane::detail_pane(s, p, layout)
            });
        }
        root = root.child(main_panes).child(if orkestia {
            orkestia::status_bar(s, layout, p)
        } else {
            status_bar(s, shown, layout, p)
        });
        if layout != Layout::Wide && s.sidebar_open {
            root = root.child(sidebar::sidebar_drawer(s, p));
        }
        if let Some(overlay) = modals::modal_overlay(s, p, (window_w, window_h)) {
            root = root.child(overlay);
        }
        if let Some(prompt) = modals::passkey_prompt_overlay(s, p, (window_w, window_h)) {
            root = root.child(prompt);
        }
        // Over any dialog, so what Settings' import, export or index rebuild reports is seen
        // while Settings stays open. The toast is inert: it never takes a dialog's clicks.
        if let Some(toast) = toast_layer(s, p) {
            root = root.child(toast);
        }
    }
    let mut splash = splash::splash_layer(s, p);
    let lock_layer = if s.lock_covers() {
        lock::lock_layer(s, p)
    } else {
        None
    };
    if let Some(mut ob) = onboarding {
        // Like the lock screen, the onboarding makes everything outside it inert: a launch
        // splash goes inside it to stay skippable (unless the lock screen is over both).
        if lock_layer.is_none()
            && let Some(splash) = splash.take()
        {
            ob = ob.child(splash);
        }
        root = root.child(ob);
        if !locked && let Some(toast) = toast_layer(s, p) {
            root = root.child(toast);
        }
    }
    if let Some(mut lock) = lock_layer {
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

fn status_bar(s: &AppState, shown: usize, layout: Layout, p: Palette) -> El {
    let mut left = row().grow(1.0).min_w(0.0).gap(7.0).center_y();
    // A narrow window keeps the counts and the clipboard state; the store path goes first.
    if layout != Layout::Narrow {
        left = left
            .child(icon(&glyphs::FOLDER, 13.0).color(p.text_faint))
            .child(
                text(s.store_dir_display.clone())
                    .key("status-summary")
                    .font(font::CAPTION)
                    .color(p.text_muted)
                    .truncate(),
            )
            .child(text("·").font(font::CAPTION).color(p.text_faint));
    }
    let left = left.child(
        text(format!("{shown} of {} shown", s.entries.len()))
            .font(font::COUNT)
            .color(p.text_muted)
            .truncate(),
    );

    let right = row()
        .gap(8.0)
        .center_y()
        .child(update_status_badge(s, p))
        .child(clipboard_status(s, p));
    status_frame(left, right, p)
}

/// Compact status-bar button shown when a verified update is available and hasn't been deferred
/// with "Later". Never opens the dialog automatically.
pub(crate) fn update_status_badge(s: &AppState, p: Palette) -> El {
    if !s.update.show_status_bar_badge() {
        return row();
    }
    let Some(avail) = s.update.status.available() else {
        return row();
    };
    let label = format!("Update {}", avail.manifest.version);
    row()
        .key("update-available-btn")
        .role("button")
        .label(format!("Update {} available", avail.manifest.version))
        .h(22.0)
        .px(8.0)
        .gap(5.0)
        .center_y()
        .radius(11.0)
        .fill(p.accent_soft)
        .hover_fill(p.card_selected)
        .cursor(Cursor::Pointer)
        .on_press(|s: &mut AppState| s.modal = Some(ModalState::Update))
        .child(icon(&glyphs::PULL, 12.0).color(p.accent_fg))
        .child(text(label).font(font::CAPTION_STRONG).color(p.accent_fg))
}

/// The status bar's clipboard countdown, or that nothing secret is on it.
fn clipboard_status(s: &AppState, p: Palette) -> El {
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
    right
}

fn status_frame(left: El, right: El, p: Palette) -> El {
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

/// `AppSpec::poll`: the splash's and the lock screen's timers, and the maximize guard.
pub fn poll(s: &mut AppState, t: f64, tx: &mut Tx) -> bool {
    // Linux window managers ignore a resizable window's "no maximize button" hint, so a
    // maximize that gets through is undone here (`toggle_maximized` restores a maximized window).
    if s.should_unmaximize(tx.window_maximized()) {
        tx.toggle_maximized();
    }
    let splash = splash::poll(s, t, tx);
    let lock = lock::poll(s, t, tx);
    splash || lock
}

pub fn on_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    s.touch();
    if s.lock_covers() {
        // Only leaving works on the lock screen; everything else needs the vault.
        return match ev.key {
            Key::Command('w') | Key::Command('q') => close_or_quit(s, ev, tx),
            _ => false,
        };
    }
    if s.onboarding.is_some() {
        // No vault shortcuts while setting one up (its own `on_escape` closes it).
        return match ev.key {
            Key::Command('w') | Key::Command('q') => close_or_quit(s, ev, tx),
            _ => false,
        };
    }
    match ev.key {
        Key::Escape if s.passkey_prompt.is_some() => {
            s.deny_passkey();
            true
        }
        Key::Escape if s.modal.is_some() => {
            if matches!(s.modal, Some(ModalState::Update)) {
                s.cancel_update_before_lock();
            }
            s.modal = None;
            true
        }
        Key::Command('k') | Key::Command('f') => {
            tx.focus("search-input", true);
            true
        }
        Key::Command('n') => {
            if s.is_orkestia() {
                s.orkestia_new_secret();
            } else {
                let modal = EditorModal::new_entry(s.selected_folder.as_deref());
                s.modal = Some(ModalState::Editor(Box::new(modal)));
            }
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
            if s.is_orkestia() {
                s.orkestia_refresh();
                s.set_toast("Refreshing the Orkestia Vault", false);
            } else {
                s.request(WorkerRequest::RefreshVault);
                s.set_toast("Vault refreshed", false);
            }
            true
        }
        Key::Command(',') => {
            s.open_settings();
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
