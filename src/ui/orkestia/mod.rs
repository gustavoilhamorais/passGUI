//! The Orkestia Vault's screen: its sidebar, the list of paths, what the vault says of the
//! selected secret (who may use it, where it may be sent, what has happened to it), and its
//! dialogs. The pass store's panes aren't reused: a secret here has no value to show.

/// The accessor of a text field on an Orkestia dialog: `dialog_field!(Editor, path)`. Without
/// that dialog up there's nothing to edit, and it points at the (hidden) search field.
macro_rules! dialog_field {
    ($dialog:ident, $field:ident) => {
        |s: &mut crate::app_state::AppState| match &mut s.modal {
            Some(crate::app_state::ModalState::Orkestia(d)) => match d.as_mut() {
                crate::orkestia::state::OrkestiaDialog::$dialog(x) => &mut x.$field,
                _ => &mut s.search,
            },
            _ => &mut s.search,
        }
    };
}

mod access;
mod connect;
mod detail;
mod editor;
mod list;

pub use connect::connect_form;
pub use detail::detail_pane;
pub use list::list_pane;

use crate::app_state::{AppState, GeneratorModal, ModalState};
use crate::orkestia::client;
use crate::orkestia::state::OrkestiaDialog;
use crate::ui::glyphs;
use crate::ui::kit::{self, RADIUS, RADIUS_LG, RADIUS_SM, Tone};
use crate::ui::modals::{SHAKE, footer_buttons};
use crate::ui::sidebar::{self, nav_row, section_header};
use crate::ui::theme::{Palette, font};
use crate::ui::{Layout, clipboard_status, status_frame};
use rune::{
    Color, Cursor, El, Icon, MotionIntent, Sequence, TextEdit, col, el, icon, row, text, text_input,
};

/// The open dialog's card ([`crate::app_state::ModalState::Orkestia`]).
pub fn dialog(s: &AppState, d: &OrkestiaDialog, p: Palette, window_w: f32) -> El {
    match d {
        OrkestiaDialog::Connect => connect::dialog(s, p),
        OrkestiaDialog::Editor(ed) => editor::dialog(ed, p),
        OrkestiaDialog::Access(form) => access::dialog(s, form, p, window_w),
        OrkestiaDialog::Confirm(c) => access::confirm(c, s.orkestia.workflows.list(), p),
    }
}

/// "All secrets" and the folders, under the vault selector; the connection below.
pub fn sidebar(s: &AppState, p: Palette) -> El {
    let vault = &s.orkestia;
    let new_btn = kit::button(
        "orkestia-new-btn",
        "New secret",
        Some(&glyphs::PLUS),
        Tone::Primary,
        p,
    )
    .w_full()
    .h(36.0)
    .help(format!("New secret ({})", kit::shortcut_label('n')))
    .on_press(|s: &mut AppState| {
        s.sidebar_open = false;
        s.orkestia_new_secret();
    });

    let all = nav_row(
        "folder-all",
        &glyphs::LAYERS,
        "All secrets",
        Some(vault.secrets.len()),
        vault.folder.is_none(),
        0.0,
        p,
    )
    .on_press(|s: &mut AppState| s.orkestia_show_folder(None));

    let mut folders = col().key("folder-tree").w_full().gap(1.0);
    for folder in &vault.folders {
        let path = folder.path.clone();
        folders = folders.child(
            nav_row(
                format!("folder:{}", folder.path),
                &glyphs::FOLDER,
                &folder.name,
                Some(folder.count),
                vault.folder.as_deref() == Some(folder.path.as_str()),
                folder.depth as f32 * 14.0,
                p,
            )
            .label(format!("Folder {}", folder.name))
            .on_press(move |s: &mut AppState| s.orkestia_show_folder(Some(path.clone()))),
        );
    }
    if vault.folders.is_empty() {
        folders = folders.child(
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

    let navigation = col()
        .w_full()
        .gap(2.0)
        .child(all)
        .child(section_header("Folders", p))
        .child(folders)
        .child(section_header("Tools", p))
        .child(generator);

    sidebar::frame(s, new_btn, navigation, p)
        .child(connection_card(s, p))
        .child(
            kit::button(
                "open-settings-btn",
                "Settings",
                Some(&glyphs::SLIDERS),
                Tone::Ghost,
                p,
            )
            .w_full()
            .justify_start()
            .help(format!("Settings ({})", kit::shortcut_label(',')))
            .on_press(|s: &mut AppState| {
                s.sidebar_open = false;
                s.open_settings();
            }),
        )
}

/// The vault's organization and mount, the connection's state, and a refresh.
fn connection_card(s: &AppState, p: Palette) -> El {
    let vault = &s.orkestia;
    let (dot, status) = match (&vault.open, &vault.error) {
        _ if vault.opening => (p.warning, "Connecting…"),
        (_, Some(_)) => (p.danger, "Not connected"),
        (Some(o), _) if o.conn.is_tls() => (p.success, "Connected · TLS"),
        (Some(_), _) => (p.success, "Connected · local"),
        _ => (p.text_faint, "Closed"),
    };
    let conn = vault
        .open
        .as_ref()
        .map(|o| &o.conn)
        .or(s.config.orkestia.as_ref());
    let org = organization_name(s);
    let mount = conn.map(|c| c.mount.clone()).unwrap_or_default();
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
                    .on_press(|s: &mut AppState| s.orkestia_refresh()),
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

/// The connected organization's name, else its id's start.
fn organization_name(s: &AppState) -> String {
    if !s.config.orkestia_name.is_empty() {
        return s.config.orkestia_name.clone();
    }
    s.config.orkestia.as_ref().map_or_else(
        || "Orkestia Vault".to_owned(),
        |c| crate::orkestia::access::short_id(&c.organization),
    )
}

/// The server, the counts, and the clipboard.
pub fn status_bar(s: &AppState, layout: Layout, p: Palette) -> El {
    let shown = s.orkestia.visible().len();
    let mut left = row().grow(1.0).min_w(0.0).gap(7.0).center_y();
    if layout != Layout::Narrow
        && let Some(conn) = &s.config.orkestia
    {
        left = left
            .child(icon(&glyphs::GLOBE, 13.0).color(p.text_faint))
            .child(
                text(conn.describe())
                    .key("status-summary")
                    .font(font::CAPTION)
                    .color(p.text_muted)
                    .truncate(),
            )
            .child(text("·").font(font::CAPTION).color(p.text_faint));
    }
    let left = left.child(
        text(format!("{shown} of {} shown", s.orkestia.secrets.len()))
            .font(font::COUNT)
            .color(p.text_muted)
            .truncate(),
    );
    let right = row()
        .gap(8.0)
        .center_y()
        .child(crate::ui::update_status_badge(s, p))
        .child(clipboard_status(s, p));
    status_frame(left, right, p)
}

/// Settings → Orkestia Vault: the connection, or a way to make one.
pub fn settings_block(s: &AppState, p: Palette) -> El {
    let (status, caption, control) = match &s.config.orkestia {
        None => (
            "Not connected".to_owned(),
            "Who may use each of your organization's secrets, where it may be sent and what \
             happened to it, next to your pass store."
                .to_owned(),
            kit::button(
                "settings-orkestia-connect-btn",
                "Connect…",
                None,
                Tone::Secondary,
                p,
            )
            .label("Connect to an Orkestia Vault"),
        ),
        Some(conn) => (
            format!("Connected · {}", conn.describe()),
            if conn.prefix.is_empty() {
                format!(
                    "{}. The API key is in your desktop keyring.",
                    organization_name(s)
                )
            } else {
                format!(
                    "{}, folder {}. The API key is in your desktop keyring.",
                    organization_name(s),
                    conn.prefix
                )
            },
            kit::button(
                "settings-orkestia-edit-btn",
                "Edit…",
                None,
                Tone::Secondary,
                p,
            )
            .label("Edit the Orkestia Vault connection"),
        ),
    };
    col()
        .w_full()
        .gap(8.0)
        .child(
            col()
                .gap(1.0)
                .child(text("Orkestia Vault").font(font::BODY_STRONG).color(p.text))
                .child(
                    text("Your organization's secrets for workflows and agents")
                        .font(font::CAPTION)
                        .color(p.text_muted),
                ),
        )
        .child(
            row()
                .key("settings-orkestia")
                .w_full()
                .padding(12.0)
                .gap(12.0)
                .center_y()
                .radius(RADIUS_LG)
                .fill(p.input_bg)
                .border(1.0, p.border_subtle)
                .child(orkestia_mark(32.0, p))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            text(status)
                                .key("settings-orkestia-status")
                                .font(font::BODY_STRONG)
                                .color(p.text)
                                .wrap(),
                        )
                        .child(text(caption).font(font::CAPTION).color(p.text_muted).wrap()),
                )
                .child(control.on_press(|s: &mut AppState| s.open_orkestia_dialog())),
        )
}

/// The Orkestia Vault's tile: a vault glyph on the accent.
pub fn orkestia_mark(size: f32, p: Palette) -> El {
    el().size(size, size)
        .radius(RADIUS)
        .center()
        .fill(p.accent_soft)
        .child(icon(&glyphs::VAULT, size * 0.5).color(p.accent_fg))
}

/// An overline that titles a group.
fn section(label: &str, p: Palette) -> El {
    row()
        .w_full()
        .pt(6.0)
        .px(4.0)
        .child(kit::overline(label, p))
}

fn field_title(label: &str, p: Palette) -> El {
    text(label.to_owned())
        .font(font::LABEL)
        .color(p.text_secondary)
}

fn caption(body: impl Into<String>, p: Palette) -> El {
    text(body.into())
        .font(font::CAPTION)
        .color(p.text_muted)
        .wrap()
}

/// A tinted box with an icon, a title and a body.
fn callout(
    key: impl Into<String>,
    glyph: &'static Icon,
    fg: Color,
    bg: Color,
    title: &str,
    body: Option<String>,
    p: Palette,
) -> El {
    let mut texts = col().grow(1.0).min_w(0.0).gap(3.0).child(
        text(title.to_owned())
            .font(font::BODY_STRONG)
            .color(p.text)
            .wrap(),
    );
    if let Some(b) = body {
        texts = texts.child(text(b).font(font::CAPTION).color(p.text_secondary).wrap());
    }
    row()
        .key(key)
        .role("note")
        .label(title.to_owned())
        .w_full()
        .padding(12.0)
        .gap(12.0)
        .center_y()
        .radius(RADIUS_LG)
        .fill(bg)
        .border(1.0, fg.alpha(0.35))
        .child(icon(glyph, 18.0).color(fg))
        .child(texts)
}

/// A dialog's error: each new one (`failures`) shakes.
fn error_callout(error: &str, failures: u32, p: Palette) -> El {
    callout(
        format!("orkestia-error-{failures}"),
        &glyphs::ALERT,
        p.danger,
        p.danger_soft,
        error,
        None,
        p,
    )
    .sequence(Sequence::new(&SHAKE).release())
    .motion_intent(MotionIntent::JIGGLE)
}

/// A button's busy state: its label, dimmed, without a press handler.
fn busy_button(key: &'static str, label: &str, p: Palette) -> El {
    row()
        .key(key)
        .role("button")
        .label(label.to_owned())
        .busy(true)
        .h(32.0)
        .px(14.0)
        .center()
        .radius(RADIUS)
        .fill(p.control)
        .border(1.0, p.border)
        .cursor(Cursor::Progress)
        .child(
            text(label.to_owned())
                .font(font::LABEL)
                .color(p.text_secondary),
        )
}

/// A dialog's footer: what went wrong, when something did, above its buttons. The body scrolls
/// and the footer doesn't, so neither is ever out of sight.
///
/// As with [`chip`], a pressed button leaves focus where it is: the dialog would otherwise give it
/// to its first field and scroll there, moving the form under the pointer.
fn dialog_footer(message: Option<El>, buttons: Vec<El>) -> El {
    let buttons = footer_buttons(
        buttons
            .into_iter()
            .map(|b| b.preserve_focus_on_press(true))
            .collect(),
    );
    match message {
        Some(message) => col().w_full().gap(12.0).child(message).child(buttons),
        None => buttons,
    }
}

/// A choice that's on or off. Pressing it leaves the field being typed in focused; else the
/// dialog would refocus its first field and take the next keys there.
fn chip(key: impl Into<String>, label: &str, on: bool, p: Palette) -> El {
    let c = row()
        .key(key)
        .role("button")
        .label(label.to_owned())
        .checked(on)
        .preserve_focus_on_press(true)
        .h(28.0)
        .px(10.0)
        .gap(5.0)
        .center()
        .radius(RADIUS_SM)
        .border(1.0, if on { p.accent } else { p.border })
        .cursor(Cursor::Pointer);
    let c = if on {
        c.fill(p.accent_soft)
            .child(icon(&glyphs::CHECK, 13.0).color(p.accent_fg))
    } else {
        c.fill(Color::TRANSPARENT).hover_fill(p.ghost_hover)
    };
    c.child(text(label.to_owned()).font(font::LABEL).color(if on {
        p.text
    } else {
        p.text_secondary
    }))
}

/// A labelled one-line field.
#[allow(clippy::too_many_arguments)]
fn line_field(
    label: &str,
    key: &'static str,
    edit: &TextEdit,
    placeholder: &str,
    glyph: Option<&'static Icon>,
    p: Palette,
    accessor: fn(&mut AppState) -> &mut TextEdit,
) -> El {
    let mut b = row()
        .w_full()
        .h(36.0)
        .px(11.0)
        .gap(8.0)
        .center_y()
        .radius(RADIUS)
        .fill(p.input_bg)
        .border(1.0, p.border)
        .hover_border(p.text_faint)
        .focus_within_ring(1.5, 0.0, p.accent)
        .cursor(Cursor::Text);
    if let Some(g) = glyph {
        b = b.child(icon(g, 16.0).color(p.text_muted));
    }
    col().w_full().gap(6.0).child(field_title(label, p)).child(
        b.child(
            text_input(edit, font::BODY)
                .key(key)
                .label(label.to_owned())
                .placeholder(placeholder.to_owned(), p.text_faint)
                .single_line()
                .color(p.text)
                .caret_color(p.accent)
                .selection_color(p.accent_soft)
                .no_focus_ring()
                .grow(1.0)
                .on_edit(accessor),
        ),
    )
}

/// "1 secret", "2 secrets", "500+ secrets" (where a listing stops).
fn count_words(n: usize) -> String {
    match n {
        1 => "1 secret".to_owned(),
        n if n >= client::MAX_LIST => format!("{n}+ secrets"),
        n => format!("{n} secrets"),
    }
}
