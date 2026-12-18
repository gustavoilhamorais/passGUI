use crate::app_state::{AppState, EditorModal, GeneratorModal, ModalState};
use crate::ui::glyphs;
use crate::ui::icons::brand_mark_pixels;
use crate::ui::kit::{self, RADIUS, RADIUS_LG, Tone};
use crate::ui::theme::{Palette, font};
use crate::unlock::UnlockMode;
use crate::worker::WorkerRequest;
use rune::{Color, Cursor, Edge, El, Icon, ScrollSpec, Transition, col, el, icon, row, text};

pub const SIDEBAR_W: f32 = 236.0;

pub fn sidebar(s: &AppState, p: Palette) -> El {
    let brand = row()
        .key("sidebar-brand")
        .w_full()
        .h(52.0)
        .px(8.0)
        .gap(10.0)
        .center_y()
        .child(
            el().key("brand-logo")
                .size(30.0, 30.0)
                .radius(8.0)
                .shadow(2.0, 6.0, p.shadow.alpha(0.35))
                .pixels(brand_mark_pixels()),
        )
        .child(
            col()
                .gap(1.0)
                .child(
                    row()
                        .child(text("pass").font(font::WORDMARK).color(p.text))
                        .child(text("GUI").font(font::WORDMARK).color(p.accent_fg)),
                )
                .child(
                    text(if s.is_orkestia() {
                        "Orkestia Vault"
                    } else {
                        "Unix password store"
                    })
                    .key("sidebar-vault-kind")
                    .font(font::CAPTION)
                    .color(p.text_muted),
                ),
        );

    let new_btn = kit::button(
        "new-entry-btn",
        "New item",
        Some(&glyphs::PLUS),
        Tone::Primary,
        p,
    )
    .w_full()
    .h(36.0)
    .help(format!("New item ({})", kit::shortcut_label('n')))
    .on_press(|s: &mut AppState| {
        s.sidebar_open = false;
        let modal = EditorModal::new_entry(s.selected_folder.as_deref());
        s.modal = Some(ModalState::Editor(Box::new(modal)));
    });

    let all_selected = s.selected_folder.is_none() && !s.deep_search_active;
    let all_items = nav_row(
        "folder-all",
        &glyphs::LAYERS,
        "All items",
        Some(s.entries.len()),
        all_selected,
        0.0,
        p,
    )
    .on_press(|s: &mut AppState| {
        s.sidebar_open = false;
        s.selected_folder = None;
        s.deep_search_active = false;
        s.list_scroll_start = 0;
        s.rebuild_filter();
    });

    let mut folder_list = col().key("folder-tree").w_full().gap(1.0);
    for folder in &s.folders {
        let is_selected = s.selected_folder.as_deref() == Some(folder.path.as_str());
        let folder_path = folder.path.clone();
        folder_list = folder_list.child(
            nav_row(
                format!("folder:{}", folder.path),
                &glyphs::FOLDER,
                &folder.name,
                Some(folder.count),
                is_selected,
                folder.depth as f32 * 14.0,
                p,
            )
            .label(format!("Folder {}", folder.name))
            .on_press(move |s: &mut AppState| {
                s.sidebar_open = false;
                s.selected_folder = Some(folder_path.clone());
                s.deep_search_active = false;
                s.list_scroll_start = 0;
                s.rebuild_filter();
            }),
        );
    }
    if s.folders.is_empty() {
        folder_list = folder_list.child(
            text("No folders yet")
                .px(10.0)
                .py(6.0)
                .font(font::CAPTION)
                .color(p.text_faint),
        );
    }

    let generator = nav_row(
        "open-generator",
        &glyphs::DICE,
        "Generator",
        None,
        false,
        0.0,
        p,
    )
    .help(format!("Password generator ({})", kit::shortcut_label('g')))
    .on_press(|s: &mut AppState| {
        s.sidebar_open = false;
        let gm = GeneratorModal::new(
            s.config.password_defaults.clone(),
            s.config.passphrase_defaults.clone(),
        );
        s.modal = Some(ModalState::Generator(gm));
    });

    let scroll_body = col()
        .w_full()
        .gap(2.0)
        .child(all_items)
        .child(section_header("Folders", p))
        .child(folder_list)
        .child(section_header("Tools", p))
        .child(generator);

    let mut root = col()
        .key("sidebar")
        .w(SIDEBAR_W)
        .h_full()
        .px(10.0)
        .pt(8.0)
        .pb(10.0)
        .gap(10.0)
        .fill(p.sidebar)
        .border_sides([0.0, 1.0, 0.0, 0.0], p.border_subtle)
        .child(brand)
        .child(new_btn)
        .child(
            col()
                .key("folder-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .child(scroll_body),
        );

    if s.is_orkestia() {
        root = root.child(orkestia_card(s, p));
    } else if s.git_status.is_repo {
        root = root.child(git_card(s, p));
    }
    if s.unlock.mode == UnlockMode::Keyring {
        root = root.child(keyring_warning(p));
    }
    root.child(footer(p))
}

/// The sidebar slid in over the panes, for windows too narrow to keep it docked. A press
/// outside it, Escape, or any of its actions slides it away.
pub fn sidebar_drawer(s: &AppState, p: Palette) -> El {
    el().key("sidebar-drawer")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .fill(p.modal_backdrop)
        .transition(Transition::opacity())
        .child(
            sidebar(s, p)
                .label("Sidebar")
                .shadow(24.0, 64.0, p.shadow)
                .modal(true, |s: &mut AppState| s.sidebar_open = false)
                .transition(Transition::move_edge(Edge::Leading)),
        )
}

/// Shown while the desktop keyring unlocks the vault: locking can't keep it shut.
fn keyring_warning(p: Palette) -> El {
    row()
        .key("keyring-warning")
        .role("button")
        .label(if cfg!(target_os = "macos") {
            "Touch ID unlocks this vault"
        } else {
            "Your desktop keyring unlocks this vault"
        })
        .help(if cfg!(target_os = "macos") {
            "Your GPG passphrase is saved in the Keychain, so Touch ID (or your Mac's password) unlocks the vault"
        } else {
            "Your GPG passphrase is saved in the desktop keyring, so the vault unlocks whenever your session does"
        })
        .w_full()
        .px(10.0)
        .py(7.0)
        .gap(9.0)
        .center_y()
        .radius(RADIUS)
        .fill(p.warning_soft)
        .border(1.0, p.warning.alpha(0.3))
        .hover_brightness(1.08)
        .press_brightness(0.95)
        .cursor(Cursor::Pointer)
        .on_press(|s: &mut AppState| {
            s.sidebar_open = false;
            s.open_keyring_modal();
        })
        .child(icon(&glyphs::ALERT, 16.0).color(p.warning))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .child(
                    text(if cfg!(target_os = "macos") {
                        "Touch ID unlocks this vault"
                    } else {
                        "Keyring unlocks this vault"
                    })
                        .font(font::CAPTION_STRONG)
                        .color(p.warning)
                        .truncate(),
                )
                .child(
                    text(if cfg!(target_os = "macos") {
                        "No passphrase, just your fingerprint"
                    } else {
                        "Locked only while your computer is"
                    })
                        .font(font::CAPTION)
                        .color(p.text_muted)
                        .truncate(),
                ),
        )
}

fn section_header(label: &str, p: Palette) -> El {
    row()
        .w_full()
        .px(10.0)
        .pt(14.0)
        .pb(4.0)
        .child(kit::overline(label, p))
}

fn nav_row(
    key: impl Into<String>,
    glyph: &'static Icon,
    label: &str,
    count: Option<usize>,
    selected: bool,
    indent: f32,
    p: Palette,
) -> El {
    let (fg, icon_fg) = if selected {
        (p.text, p.accent_fg)
    } else {
        (p.text_secondary, p.text_muted)
    };
    let mut r = row()
        .key(key)
        .role("button")
        .label(label.to_owned())
        .checked(selected)
        .w_full()
        .h(32.0)
        .pl(10.0 + indent)
        .pr(10.0)
        .gap(10.0)
        .center_y()
        .radius(RADIUS)
        .cursor(Cursor::Pointer)
        .hover_group();
    r = if selected {
        r.fill(p.card_selected)
    } else {
        r.fill(Color::TRANSPARENT).hover_fill(p.ghost_hover)
    };
    r = r
        .child(icon(glyph, 16.0).color(icon_fg).group_color(if selected {
            p.accent_fg
        } else {
            p.text_secondary
        }))
        .child(
            text(label.to_owned())
                .font(if selected {
                    font::BODY_STRONG
                } else {
                    font::BODY
                })
                .color(fg)
                .grow(1.0)
                .truncate(),
        );
    if let Some(n) = count {
        r = r.child(text(n.to_string()).font(font::COUNT).color(if selected {
            p.accent_fg
        } else {
            p.text_faint
        }));
    }
    r
}

/// The open Orkestia Vault: organization, mount, and a refresh.
fn orkestia_card(s: &AppState, p: Palette) -> El {
    let (dot, status) = match (&s.orkestia.open, &s.orkestia.error, s.orkestia.opening) {
        (_, _, true) => (p.warning, "Connecting…".to_owned()),
        (_, Some(_), _) => (p.danger, "Not connected".to_owned()),
        (Some(_), _, _) => (p.success, "Connected · TLS".to_owned()),
        _ => (p.text_faint, "Closed".to_owned()),
    };
    let (org, mount) = match (&s.orkestia.open, &s.config.orkestia) {
        (Some(o), _) => (
            if o.identity.organization_name.is_empty() {
                o.identity.organization.chars().take(8).collect()
            } else {
                o.identity.organization_name.clone()
            },
            o.conn.mount.clone(),
        ),
        (None, Some(c)) => (c.organization.chars().take(8).collect(), c.mount.clone()),
        (None, None) => (String::new(), String::new()),
    };
    col()
        .key("orkestia-card")
        .w_full()
        .padding(10.0)
        .gap(8.0)
        .radius(RADIUS_LG)
        .fill(p.card)
        .border(1.0, p.border_subtle)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(icon(&glyphs::VAULT, 15.0).color(p.accent_fg))
                .child(
                    text(org)
                        .font(font::LABEL)
                        .color(p.text)
                        .grow(1.0)
                        .truncate(),
                )
                .child(
                    kit::icon_button_sized(
                        "orkestia-refresh",
                        &glyphs::REFRESH,
                        "Refresh the Orkestia Vault",
                        26.0,
                        p,
                    )
                    .on_press(|s: &mut AppState| {
                        match (s.orkestia.open.is_some(), s.config.orkestia.clone()) {
                            (true, _) => s.request(WorkerRequest::RefreshVault),
                            (false, Some(conn)) => s.open_orkestia(conn),
                            (false, None) => {}
                        }
                    }),
                ),
        )
        .child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .child(el().size(7.0, 7.0).radius(3.5).fill(dot))
                .child(
                    text(status)
                        .font(font::CAPTION)
                        .color(p.text_muted)
                        .grow(1.0),
                )
                .child(text(mount).font(font::COUNT).color(p.text_muted)),
        )
}

fn git_card(s: &AppState, p: Palette) -> El {
    let dirty = s.git_status.dirty_count;
    let (dot, status) = if dirty > 0 {
        (p.warning, format!("{dirty} uncommitted"))
    } else {
        (p.success, "In sync".to_owned())
    };
    let mut sync_detail = String::new();
    if s.git_status.ahead > 0 {
        sync_detail.push_str(&format!("↑{} ", s.git_status.ahead));
    }
    if s.git_status.behind > 0 {
        sync_detail.push_str(&format!("↓{}", s.git_status.behind));
    }

    col()
        .key("git-sync-card")
        .w_full()
        .padding(10.0)
        .gap(8.0)
        .radius(RADIUS_LG)
        .fill(p.card)
        .border(1.0, p.border_subtle)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(icon(&glyphs::BRANCH, 15.0).color(p.text_muted))
                .child(
                    text(s.git_status.branch.clone())
                        .font(font::LABEL)
                        .color(p.text)
                        .grow(1.0)
                        .truncate(),
                )
                .child(
                    kit::icon_button_sized(
                        "git-pull",
                        &glyphs::PULL,
                        "Pull (pass git pull)",
                        26.0,
                        p,
                    )
                    .on_press(|s: &mut AppState| s.request(WorkerRequest::GitPull)),
                )
                .child(
                    kit::icon_button_sized(
                        "git-push",
                        &glyphs::PUSH,
                        "Push (pass git push)",
                        26.0,
                        p,
                    )
                    .on_press(|s: &mut AppState| s.request(WorkerRequest::GitPush)),
                ),
        )
        .child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .child(el().size(7.0, 7.0).radius(3.5).fill(dot))
                .child(
                    text(status)
                        .font(font::CAPTION)
                        .color(p.text_muted)
                        .grow(1.0),
                )
                .child(text(sync_detail).font(font::COUNT).color(p.text_muted)),
        )
}

fn footer(p: Palette) -> El {
    row()
        .key("sidebar-footer")
        .w_full()
        .gap(6.0)
        .center_y()
        .child(
            kit::button(
                "lock-vault-btn",
                "Lock vault",
                Some(&glyphs::LOCK),
                Tone::Ghost,
                p,
            )
            .grow(1.0)
            .justify_start()
            .help(format!(
                "Lock vault and clear the gpg-agent cache ({})",
                kit::shortcut_label('l')
            ))
            .on_press_tx(|s: &mut AppState, tx| {
                s.sidebar_open = false;
                s.lock_vault(Some(tx));
            }),
        )
        .child(
            kit::icon_button(
                "open-settings-btn",
                &glyphs::SLIDERS,
                &format!("Settings ({})", kit::shortcut_label(',')),
                p,
            )
            .size(32.0, 32.0)
            .radius(RADIUS)
            .on_press(|s: &mut AppState| {
                s.sidebar_open = false;
                s.open_settings();
            }),
        )
}
