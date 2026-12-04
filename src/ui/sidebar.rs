use crate::app_state::{AppState, GeneratorModal, ModalState};
use crate::ui::icons::app_icon_pixels;
use crate::ui::theme::Palette;
use crate::worker::WorkerRequest;
use rune::tok::{radius, space, type_};
use rune::{El, ScrollSpec, col, el, row, text};

pub fn sidebar(s: &AppState, p: Palette) -> El {
    let brand = row()
        .key("sidebar-brand")
        .w_full()
        .h(54.0)
        .px(space::S3)
        .gap(space::S2)
        .center_y()
        .child(
            el().key("brand-logo")
                .size(28.0, 28.0)
                .pixels(app_icon_pixels()),
        )
        .child(
            col()
                .child(text("passGUI").font(type_::TITLE).color(p.text))
                .child(
                    text(format!("{} items", s.entries.len()))
                        .font(type_::SECTION)
                        .color(p.text_muted),
                ),
        );

    let all_selected = s.selected_folder.is_none() && !s.deep_search_active;
    let all_items_btn = row()
        .key("folder-all")
        .role("button")
        .label("All Items")
        .w_full()
        .h(34.0)
        .px(space::S3)
        .radius(radius::MD)
        .center_y()
        .justify_between()
        .fill(if all_selected { p.card_selected } else { p.sidebar })
        .hover(if all_selected { p.card_selected } else { p.card_hover })
        .on_press(|s: &mut AppState| {
            s.selected_folder = None;
            s.deep_search_active = false;
            s.rebuild_filter();
        })
        .child(
            text("All Items")
                .font(type_::LABEL)
                .color(if all_selected { p.accent } else { p.text }),
        )
        .child(
            text(s.entries.len().to_string())
                .font(type_::SECTION)
                .color(p.text_muted),
        );

    let mut folder_list = col().key("folder-tree").w_full().gap(2.0);
    for folder in &s.folders {
        let is_selected = s.selected_folder.as_deref() == Some(folder.path.as_str());
        let folder_path = folder.path.clone();
        let indent = (folder.depth as f32) * 12.0;
        let row_el = row()
            .key(format!("folder:{}", folder.path))
            .role("button")
            .label(format!("Folder {}", folder.name))
            .w_full()
            .h(30.0)
            .pl(space::S3 + indent)
            .pr(space::S3)
            .radius(radius::MD)
            .center_y()
            .justify_between()
            .fill(if is_selected { p.card_selected } else { p.sidebar })
            .hover(if is_selected { p.card_selected } else { p.card_hover })
            .on_press(move |s: &mut AppState| {
                s.selected_folder = Some(folder_path.clone());
                s.deep_search_active = false;
                s.rebuild_filter();
            })
            .child(
                text(&folder.name)
                    .font(type_::BODY)
                    .color(if is_selected { p.accent } else { p.text_secondary }),
            )
            .child(
                text(folder.count.to_string())
                    .font(type_::SECTION)
                    .color(p.text_muted),
            );
        folder_list = folder_list.child(row_el);
    }

    let git_card = if s.git_status.is_repo {
        let status_label = if s.git_status.dirty_count > 0 {
            format!("{} ({} changed)", s.git_status.branch, s.git_status.dirty_count)
        } else {
            format!("{} (clean)", s.git_status.branch)
        };
        Some(
            col()
                .key("git-sync-card")
                .w_full()
                .px(space::S2)
                .py(space::S2)
                .gap(space::S2)
                .radius(radius::MD)
                .fill(p.card)
                .border(1.0, p.border_subtle)
                .child(
                    row()
                        .w_full()
                        .justify_between()
                        .center_y()
                        .child(text("Git Vault").font(type_::SECTION).color(p.text_muted))
                        .child(text(status_label).font(type_::SECTION).color(p.success)),
                )
                .child(
                    row()
                        .w_full()
                        .gap(space::S2)
                        .child(small_sidebar_btn("git-pull", "Pull", p, |s| {
                            s.request(WorkerRequest::GitPull);
                        }))
                        .child(small_sidebar_btn("git-push", "Push", p, |s| {
                            s.request(WorkerRequest::GitPush);
                        })),
                ),
        )
    } else {
        None
    };

    let footer = col()
        .key("sidebar-footer")
        .w_full()
        .gap(space::S2)
        .child(sidebar_action_btn("open-generator", "Generator", p, |s| {
            let gm = GeneratorModal::new(
                s.config.password_defaults.clone(),
                s.config.passphrase_defaults.clone(),
            );
            s.modal = Some(ModalState::Generator(gm));
        }))
        .child(
            row()
                .w_full()
                .gap(space::S2)
                .child(
                    row()
                        .key("lock-vault-btn")
                        .role("button")
                        .label("Lock Vault")
                        .grow(1.0)
                        .h(30.0)
                        .center()
                        .radius(radius::MD)
                        .fill(p.card)
                        .hover(p.card_hover)
                        .border(1.0, p.border_subtle)
                        .on_press_tx(|s: &mut AppState, tx| s.lock_vault(Some(tx)))
                        .child(text("Lock").font(type_::LABEL).color(p.text_secondary)),
                )
                .child(
                    row()
                        .key("open-settings-btn")
                        .role("button")
                        .label("Settings")
                        .grow(1.0)
                        .h(30.0)
                        .center()
                        .radius(radius::MD)
                        .fill(p.card)
                        .hover(p.card_hover)
                        .border(1.0, p.border_subtle)
                        .on_press(|s: &mut AppState| {
                            s.modal = Some(ModalState::Settings);
                        })
                        .child(text("Settings").font(type_::LABEL).color(p.text_secondary)),
                ),
        );

    let mut root = col()
        .key("sidebar")
        .w(218.0)
        .h_full()
        .px(space::S2)
        .py(space::S2)
        .gap(space::S2)
        .fill(p.sidebar)
        .child(brand)
        .child(all_items_btn)
        .child(
            text("FOLDERS")
                .px(space::S3)
                .pt(space::S2)
                .font(type_::SECTION)
                .color(p.text_muted),
        )
        .child(
            col()
                .key("folder-scroll")
                .w_full()
                .grow(1.0)
                .scroll(ScrollSpec::default())
                .child(folder_list),
        );

    if let Some(gc) = git_card {
        root = root.child(gc);
    }
    root.child(footer)
}

fn sidebar_action_btn(
    key: &'static str,
    label: &'static str,
    p: Palette,
    f: impl Fn(&mut AppState) + 'static,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .w_full()
        .h(32.0)
        .px(space::S3)
        .center()
        .radius(radius::MD)
        .fill(p.accent_soft)
        .hover(p.card_selected)
        .on_press(f)
        .child(text(label).font(type_::LABEL).color(p.accent))
}

fn small_sidebar_btn(
    key: &'static str,
    label: &'static str,
    p: Palette,
    f: impl Fn(&mut AppState) + 'static,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .grow(1.0)
        .h(26.0)
        .center()
        .radius(radius::SM)
        .fill(p.input_bg)
        .hover(p.card_hover)
        .border(1.0, p.border_subtle)
        .on_press(f)
        .child(text(label).font(type_::SECTION).color(p.text_secondary))
}
