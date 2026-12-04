pub mod detail_pane;
pub mod icons;
pub mod list_pane;
pub mod modals;
pub mod sidebar;
pub mod theme;

use crate::app_state::{AppState, EditorModal, GeneratorModal, ModalState};
use crate::ui::theme::Palette;
use crate::worker::WorkerRequest;
use rune::tok::{radius, space, type_};
use rune::{Cx, El, Key, KeyEvent, Tx, col, row, text};

pub fn view(s: &AppState, cx: &mut Cx<AppState>) -> El {
    let p = Palette::for_dark(s.is_dark(cx.system_dark()));

    let main_panes = row()
        .key("main-panes")
        .w_full()
        .grow(1.0)
        .child(sidebar::sidebar(s, p))
        .child(list_pane::list_pane(s, p))
        .child(detail_pane::detail_pane(s, p));

    let status_bar = status_bar(s, p);

    let mut root = col()
        .key("root")
        .w_full()
        .h_full()
        .fill(p.bg)
        .child(main_panes)
        .child(status_bar);

    if let Some(overlay) = modals::modal_overlay(s, p) {
        root = root.child(overlay);
    }

    root
}

fn status_bar(s: &AppState, p: Palette) -> El {
    let left_text = if let Some(toast) = &s.toast {
        text(&toast.message)
            .key("status-toast")
            .font(type_::CAPTION)
            .color(if toast.is_error { p.danger } else { p.success })
    } else {
        text(format!(
            "{} showing / {} total  |  {}",
            s.filtered_indices.len(),
            s.entries.len(),
            s.store_dir_display
        ))
        .key("status-summary")
        .font(type_::CAPTION)
        .color(p.text_muted)
    };

    let mut right = row().gap(space::S2).center_y();
    if let Some(rem) = s.clipboard_remaining_secs() {
        right = right
            .child(
                text(format!("Clipboard clears in {rem}s"))
                    .key("clipboard-countdown")
                    .font(type_::CAPTION)
                    .color(p.warning),
            )
            .child(
                row()
                    .key("clear-clipboard-btn")
                    .role("button")
                    .label("Clear Clipboard")
                    .h(20.0)
                    .px(space::S2)
                    .center()
                    .radius(radius::SM)
                    .fill(p.warning_soft)
                    .on_press_tx(|s: &mut AppState, tx| s.clear_clipboard(tx))
                    .child(text("Clear").font(type_::CAPTION).color(p.warning)),
            );
    }

    row()
        .key("status-bar")
        .w_full()
        .h(28.0)
        .px(space::S3)
        .justify_between()
        .center_y()
        .fill(p.status_bar)
        .border_top(1.0, p.border_subtle)
        .child(left_text)
        .child(right)
}

pub fn on_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    s.touch();
    match ev.key {
        Key::Escape if s.modal.is_some() => {
            s.modal = None;
            true
        }
        Key::Command('k') | Key::Command('f') => {
            tx.focus("search-input");
            true
        }
        Key::Command('n') => {
            let modal = EditorModal::new_entry(s.selected_folder.as_deref());
            s.modal = Some(ModalState::Editor(Box::new(modal)));
            true
        }
        Key::Command('g') => {
            let gen = GeneratorModal::new(
                s.config.password_defaults.clone(),
                s.config.passphrase_defaults.clone(),
            );
            s.modal = Some(ModalState::Generator(gen));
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
        Key::Command('w') => {
            if s.config.close_to_tray {
                tx.close_window();
            } else {
                tx.quit();
            }
            true
        }
        Key::Command('q') => {
            tx.quit();
            true
        }
        _ => false,
    }
}
