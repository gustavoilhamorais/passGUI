use crate::app_state::{
    AppState, EditorModal, GeneratorModal, GeneratorMode, KeyringModal, ModalState, RenameModal,
    RenamePasskeyModal,
};
use crate::browser::requests::{CreateTarget, PromptKind};
use crate::config::ThemeMode;
use crate::generator::{assess_strength, generate_password};
use crate::passkey::origin::registrable_domain;
use crate::transfer::{ImportPreview, ImportTarget};
use crate::ui::glyphs;
use crate::ui::kit::{self, RADIUS, RADIUS_LG, RADIUS_SM, RADIUS_XL, Tone};
use crate::ui::theme::{Palette, font};
use crate::unlock::UnlockMode;
use crate::worker::WorkerRequest;
use rune::{
    Beat, Color, Cursor, Easing, El, FileDialogOptions, Icon, MotionIntent, ScrollSpec, Sequence,
    TextEdit, Transition, col, el, icon, row, text, text_input,
};

/// Clear space kept around a modal card in a small window.
const MODAL_MARGIN: f32 = 24.0;

pub const KEYRING_PASSPHRASE_KEY: &str = "keyring-passphrase";

/// A rejected passphrase in the keyring dialog shakes its field.
pub(super) static SHAKE: [Beat; 6] = [
    Beat::new(0.0),
    Beat::new(0.05)
        .translate(-8.0, 0.0)
        .easing(Easing::EASE_OUT),
    Beat::new(0.13).translate(7.0, 0.0),
    Beat::new(0.21).translate(-4.0, 0.0),
    Beat::new(0.29).translate(2.0, 0.0),
    Beat::new(0.36).translate(0.0, 0.0).easing(Easing::EASE_OUT),
];

/// The window's size caps the card's: a card wider than the window narrows, and one taller
/// than it scrolls its body.
pub fn modal_overlay(s: &AppState, p: Palette, (window_w, window_h): (f32, f32)) -> Option<El> {
    let modal = s.modal.as_ref()?;
    let card = match modal {
        ModalState::Editor(ed) => editor_modal(ed, p),
        ModalState::Generator(gm) => generator_modal(gm, p),
        ModalState::ConfirmDelete { path } => confirm_delete_modal(path, p),
        ModalState::Rename(ren) => rename_modal(ren, p),
        ModalState::Settings => settings_modal(s, p),
        ModalState::Keyring(m) => keyring_modal(m, p),
        ModalState::RenamePasskey(m) => rename_passkey_modal(m, p),
        ModalState::ConfirmDeletePasskey { path } => confirm_delete_passkey_modal(path, p),
        ModalState::ImportPasskeys(preview) => import_passkeys_modal(preview, p),
        ModalState::ExportPasskeys { single } => export_passkeys_modal(s, single.as_deref(), p),
        ModalState::ConfirmFlatpakBrowser(status) => confirm_flatpak_browser_modal(status, p),
        ModalState::Orkestia(dialog) => crate::ui::orkestia::dialog(s, dialog, p, window_w),
        ModalState::Update => update_modal(s, p),
    };

    Some(
        el().key("modal-backdrop")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .center()
            .fill(p.modal_backdrop)
            .child(
                card.max_w((window_w - 2.0 * MODAL_MARGIN).max(280.0))
                    .max_h((window_h - 2.0 * MODAL_MARGIN).max(160.0)),
            ),
    )
}

/// The shared modal frame: header (icon, title, subtitle, close), body, footer.
#[allow(clippy::too_many_arguments)]
pub(super) fn shell(
    key: &'static str,
    glyph: &'static Icon,
    glyph_fg: Color,
    glyph_bg: Color,
    title: &str,
    subtitle: Option<&str>,
    width: f32,
    header_extra: Option<El>,
    body: El,
    footer: El,
    p: Palette,
) -> El {
    shell_closing(
        key,
        (glyph, glyph_fg, glyph_bg),
        title,
        subtitle,
        width,
        header_extra,
        body,
        footer,
        p,
        |s| s.modal = None,
    )
}

/// [`shell`] whose close button and Escape run `on_close`.
#[allow(clippy::too_many_arguments)]
pub(super) fn shell_closing(
    key: &'static str,
    (glyph, glyph_fg, glyph_bg): (&'static Icon, Color, Color),
    title: &str,
    subtitle: Option<&str>,
    width: f32,
    header_extra: Option<El>,
    body: El,
    footer: El,
    p: Palette,
    on_close: fn(&mut AppState),
) -> El {
    let mut titles = col().grow(1.0).min_w(0.0).gap(2.0).child(
        text(title.to_owned())
            .font(font::TITLE)
            .color(p.text)
            .truncate(),
    );
    if let Some(sub) = subtitle {
        // Wraps: a secret's path, which names what the dialog acts on, can be long.
        titles = titles.child(
            text(sub.to_owned())
                .font(font::CAPTION)
                .color(p.text_muted)
                .wrap(),
        );
    }
    let mut header = row()
        .w_full()
        .px(20.0)
        .pt(18.0)
        .pb(14.0)
        .gap(12.0)
        .center_y()
        .child(
            el().size(34.0, 34.0)
                .radius(RADIUS + 1.0)
                .center()
                .fill(glyph_bg)
                .child(icon(glyph, 18.0).color(glyph_fg)),
        )
        .child(titles);
    if let Some(extra) = header_extra {
        header = header.child(extra);
    }
    header = header.child(
        kit::icon_button_sized(format!("{key}-x"), &glyphs::CLOSE, "Close", 28.0, p)
            .on_press(on_close),
    );

    col()
        .key(key)
        .role("dialog")
        .label(title.to_owned())
        // Everything outside the card is inert while it is up: presses on the backdrop (or
        // anywhere the card doesn't handle) never reach the panes behind it. Escape closes it;
        // an outside press doesn't, so a half-filled form isn't lost to a stray click.
        .modal(false, on_close)
        .w(width)
        .radius(RADIUS_XL)
        .fill(p.modal_bg)
        .border(1.0, p.border)
        .shadow(24.0, 64.0, p.shadow)
        .shadow(2.0, 6.0, p.shadow.alpha(0.3))
        .child(header)
        // Shrinks (and scrolls) only when the card hits its height cap in a short window.
        .child(
            col()
                .w_full()
                .min_h(0.0)
                .shrink()
                .scroll(ScrollSpec::default())
                .px(20.0)
                .pb(18.0)
                .gap(14.0)
                .child(body),
        )
        .child(
            row()
                .w_full()
                .px(20.0)
                .py(14.0)
                .gap(8.0)
                .center_y()
                .justify_end()
                .radius(RADIUS_XL)
                .corners([0.0, 0.0, RADIUS_XL, RADIUS_XL])
                .fill(if p.dark { p.sidebar } else { p.list_bg })
                .border_sides([1.0, 0.0, 0.0, 0.0], p.border_subtle)
                .child(footer),
        )
}

pub(super) fn footer_buttons(items: Vec<El>) -> El {
    let mut r = row().w_full().gap(8.0).center_y().justify_end();
    for i in items {
        r = r.child(i);
    }
    r
}

fn editor_modal(ed: &EditorModal, p: Palette) -> El {
    let (title, subtitle) = if ed.is_new {
        ("New item", "Saved as an encrypted file in your pass store")
    } else {
        (
            "Edit item",
            "Re-encrypted with your store's GPG key on save",
        )
    };

    let mode_switch = row().w(170.0).child(kit::segmented(
        vec![
            kit::segment("editor-mode-fields", "Fields", None, !ed.raw_mode, p)
                .on_press(|s: &mut AppState| set_editor_raw(s, false)),
            kit::segment("editor-mode-toggle", "Raw", None, ed.raw_mode, p)
                .label("Toggle Raw Mode")
                .on_press(|s: &mut AppState| set_editor_raw(s, true)),
        ],
        p,
    ));

    let mut form = col().w_full().gap(14.0).child(kit::field(
        "Path",
        "editor-path",
        &ed.path,
        "folder/name, e.g. work/github",
        p,
        |s: &mut AppState| match s.modal.as_mut() {
            Some(ModalState::Editor(e)) => &mut e.path,
            _ => &mut s.search,
        },
    ));

    if ed.raw_mode {
        form = form.child(
            col()
                .w_full()
                .gap(6.0)
                .child(
                    text("Entry content")
                        .font(font::LABEL)
                        .color(p.text_secondary),
                )
                .child(textarea(
                    "editor-raw",
                    "Raw pass entry content",
                    &ed.raw_body,
                    230.0,
                    true,
                    p,
                    |s: &mut AppState| match s.modal.as_mut() {
                        Some(ModalState::Editor(e)) => &mut e.raw_body,
                        _ => &mut s.search,
                    },
                ))
                .child(
                    text("First line is the password; following lines are key: value fields.")
                        .font(font::CAPTION)
                        .color(p.text_muted),
                ),
        );
    } else {
        let password = kit::input(
            "editor-password",
            "Password",
            &ed.password,
            "Type or generate",
            None,
            p,
            |s: &mut AppState| match s.modal.as_mut() {
                Some(ModalState::Editor(e)) => &mut e.password,
                _ => &mut s.search,
            },
        )
        .pr(4.0)
        .child(
            row()
                .key("editor-gen-pw-btn")
                .role("button")
                .label("Generate Password")
                .help("Fill with a generated password")
                .h(28.0)
                .pl(7.0)
                .pr(9.0)
                .gap(5.0)
                .center()
                .radius(RADIUS_SM)
                .fill(p.accent_soft)
                .hover_fill(p.card_selected)
                .cursor(Cursor::Pointer)
                .on_press(|s: &mut AppState| {
                    let pw = generate_password(&s.config.password_defaults);
                    if let Some(ModalState::Editor(e)) = s.modal.as_mut() {
                        e.password = TextEdit::new(pw.as_str());
                    }
                })
                .child(icon(&glyphs::DICE, 14.0).color(p.accent_fg))
                .child(text("Generate").font(font::LABEL).color(p.accent_fg)),
        );

        let strength = if ed.password.text.is_empty() {
            None
        } else {
            let h = assess_strength(&ed.password.text);
            Some(
                row()
                    .gap(8.0)
                    .center_y()
                    .child(kit::strength_meter(h.level, 4.0, p).w(80.0))
                    .child(
                        text(format!("{} · {:.0} bits", h.level.label(), h.entropy_bits))
                            .font(font::CAPTION)
                            .color(kit::strength_color(h.level, p)),
                    ),
            )
        };
        let mut pw_col = col()
            .w_full()
            .gap(6.0)
            .child(text("Password").font(font::LABEL).color(p.text_secondary))
            .child(password);
        if let Some(st) = strength {
            pw_col = pw_col.child(st);
        }

        form = form
            .child(
                row()
                    .w_full()
                    .gap(12.0)
                    .child(el().grow(1.0).child(kit::field(
                        "Username",
                        "editor-username",
                        &ed.username,
                        "name@example.com",
                        p,
                        |s: &mut AppState| match s.modal.as_mut() {
                            Some(ModalState::Editor(e)) => &mut e.username,
                            _ => &mut s.search,
                        },
                    )))
                    .child(el().grow(1.0).child(kit::field(
                        "Website",
                        "editor-url",
                        &ed.url,
                        "https://",
                        p,
                        |s: &mut AppState| match s.modal.as_mut() {
                            Some(ModalState::Editor(e)) => &mut e.url,
                            _ => &mut s.search,
                        },
                    ))),
            )
            .child(pw_col)
            .child(kit::field(
                "One-time code (TOTP)",
                "editor-totp",
                &ed.totp,
                "otpauth://totp/… or a Base32 secret",
                p,
                |s: &mut AppState| match s.modal.as_mut() {
                    Some(ModalState::Editor(e)) => &mut e.totp,
                    _ => &mut s.search,
                },
            ))
            .child(
                col()
                    .w_full()
                    .gap(6.0)
                    .child(text("Notes").font(font::LABEL).color(p.text_secondary))
                    .child(textarea(
                        "editor-notes",
                        "Notes",
                        &ed.notes,
                        76.0,
                        false,
                        p,
                        |s: &mut AppState| match s.modal.as_mut() {
                            Some(ModalState::Editor(e)) => &mut e.notes,
                            _ => &mut s.search,
                        },
                    )),
            );
    }

    let footer = footer_buttons(vec![
        kit::button("editor-cancel-btn", "Cancel", None, Tone::Ghost, p)
            .on_press(|s: &mut AppState| s.modal = None),
        kit::button(
            "editor-save-btn",
            if ed.is_new {
                "Create item"
            } else {
                "Save changes"
            },
            Some(&glyphs::CHECK),
            Tone::Primary,
            p,
        )
        .label("Save Entry")
        .on_press(|s: &mut AppState| {
            let Some(ModalState::Editor(e)) = s.modal.as_ref() else {
                return;
            };
            let path = e.path.text.trim().trim_start_matches('/').to_owned();
            if path.is_empty() {
                s.set_toast("Entry path cannot be empty", true);
                return;
            }
            let content = e.build_content();
            let force = !e.is_new;
            s.request(WorkerRequest::SaveEntry {
                path,
                content,
                force,
            });
        }),
    ]);

    shell(
        "editor-modal",
        if ed.is_new {
            &glyphs::PLUS
        } else {
            &glyphs::PENCIL
        },
        p.accent_fg,
        p.accent_soft,
        title,
        Some(subtitle),
        560.0,
        Some(mode_switch),
        form,
        footer,
        p,
    )
}

fn set_editor_raw(s: &mut AppState, raw: bool) {
    if let Some(ModalState::Editor(e)) = s.modal.as_mut()
        && e.raw_mode != raw
    {
        if raw {
            let content = e.build_content();
            e.raw_body = TextEdit::new(content.as_str());
        }
        e.raw_mode = raw;
    }
}

#[allow(clippy::too_many_arguments)]
fn textarea(
    key: &'static str,
    label: &str,
    edit: &TextEdit,
    height: f32,
    mono: bool,
    p: Palette,
    accessor: fn(&mut AppState) -> &mut TextEdit,
) -> El {
    el().w_full()
        .h(height)
        .px(11.0)
        .py(9.0)
        .radius(RADIUS)
        .fill(p.input_bg)
        .border(1.0, p.border)
        .hover_border(p.text_faint)
        .focus_within_ring(1.5, 0.0, p.accent)
        .cursor(Cursor::Text)
        .child(
            text_input(edit, if mono { font::MONO_SMALL } else { font::BODY })
                .key(key)
                .label(label.to_owned())
                .color(p.text)
                .caret_color(p.accent)
                .selection_color(p.accent_soft)
                .no_focus_ring()
                .w_full()
                .h_full()
                .on_edit(accessor),
        )
}

fn generator_modal(gm: &GeneratorModal, p: Palette) -> El {
    let health = assess_strength(&gm.preview);

    let mode_tabs = kit::segmented(
        vec![
            kit::segment(
                "gen-mode-pw",
                "Password",
                Some(&glyphs::KEY),
                gm.mode == GeneratorMode::Password,
                p,
            )
            .on_press(|s: &mut AppState| {
                if let Some(ModalState::Generator(g)) = s.modal.as_mut() {
                    g.mode = GeneratorMode::Password;
                    g.regenerate();
                }
            }),
            kit::segment(
                "gen-mode-phrase",
                "Passphrase",
                Some(&glyphs::NOTE),
                gm.mode == GeneratorMode::Passphrase,
                p,
            )
            .on_press(|s: &mut AppState| {
                if let Some(ModalState::Generator(g)) = s.modal.as_mut() {
                    g.mode = GeneratorMode::Passphrase;
                    g.regenerate();
                }
            }),
        ],
        p,
    );

    let preview = col()
        .key("gen-preview")
        .w_full()
        .padding(16.0)
        .gap(12.0)
        .radius(RADIUS_LG)
        .fill(p.input_bg)
        .border(1.0, p.border_subtle)
        .child(
            row()
                .w_full()
                .gap(10.0)
                .child(
                    text(gm.preview.as_str())
                        .key("gen-preview-text")
                        .font(font::MONO_LARGE)
                        .color(p.text)
                        .wrap()
                        .grow(1.0)
                        .min_w(0.0)
                        .selectable(true),
                )
                .child(
                    kit::icon_button("gen-regen-btn", &glyphs::REFRESH, "Regenerate", p).on_press(
                        |s: &mut AppState| {
                            if let Some(ModalState::Generator(g)) = s.modal.as_mut() {
                                g.regenerate();
                            }
                        },
                    ),
                ),
        )
        .child(
            row()
                .w_full()
                .gap(10.0)
                .center_y()
                .child(kit::strength_meter(health.level, 5.0, p).grow(1.0))
                .child(
                    text(format!(
                        "{} · {:.0} bits",
                        health.level.label(),
                        health.entropy_bits
                    ))
                    .font(font::CAPTION_STRONG)
                    .color(kit::strength_color(health.level, p)),
                ),
        );

    let options = match gm.mode {
        GeneratorMode::Password => col()
            .w_full()
            .gap(12.0)
            .child(stepper_row(
                "Length",
                "characters",
                gm.pw_opts.length,
                "gen-len-dec",
                "gen-len-inc",
                p,
                |s| {
                    if let Some(ModalState::Generator(g)) = s.modal.as_mut() {
                        g.pw_opts.length = g.pw_opts.length.saturating_sub(2).max(8);
                        g.regenerate();
                    }
                },
                |s| {
                    if let Some(ModalState::Generator(g)) = s.modal.as_mut() {
                        g.pw_opts.length = (g.pw_opts.length + 2).min(64);
                        g.regenerate();
                    }
                },
            ))
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .child(chip("gen-upper", "A–Z", gm.pw_opts.uppercase, p, |s| {
                        if let Some(ModalState::Generator(g)) = s.modal.as_mut() {
                            g.pw_opts.uppercase = !g.pw_opts.uppercase;
                            g.regenerate();
                        }
                    }))
                    .child(chip("gen-lower", "a–z", gm.pw_opts.lowercase, p, |s| {
                        if let Some(ModalState::Generator(g)) = s.modal.as_mut() {
                            g.pw_opts.lowercase = !g.pw_opts.lowercase;
                            g.regenerate();
                        }
                    }))
                    .child(chip("gen-digits", "0–9", gm.pw_opts.digits, p, |s| {
                        if let Some(ModalState::Generator(g)) = s.modal.as_mut() {
                            g.pw_opts.digits = !g.pw_opts.digits;
                            g.regenerate();
                        }
                    }))
                    .child(chip("gen-symbols", "!@#", gm.pw_opts.symbols, p, |s| {
                        if let Some(ModalState::Generator(g)) = s.modal.as_mut() {
                            g.pw_opts.symbols = !g.pw_opts.symbols;
                            g.regenerate();
                        }
                    })),
            ),
        GeneratorMode::Passphrase => col()
            .w_full()
            .gap(12.0)
            .child(stepper_row(
                "Words",
                "in the phrase",
                gm.phrase_opts.words,
                "gen-words-dec",
                "gen-words-inc",
                p,
                |s| {
                    if let Some(ModalState::Generator(g)) = s.modal.as_mut() {
                        g.phrase_opts.words = g.phrase_opts.words.saturating_sub(1).max(3);
                        g.regenerate();
                    }
                },
                |s| {
                    if let Some(ModalState::Generator(g)) = s.modal.as_mut() {
                        g.phrase_opts.words = (g.phrase_opts.words + 1).min(10);
                        g.regenerate();
                    }
                },
            ))
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .child(chip(
                        "gen-cap",
                        "Capitalize",
                        gm.phrase_opts.capitalize,
                        p,
                        |s| {
                            if let Some(ModalState::Generator(g)) = s.modal.as_mut() {
                                g.phrase_opts.capitalize = !g.phrase_opts.capitalize;
                                g.regenerate();
                            }
                        },
                    ))
                    .child(chip(
                        "gen-num",
                        "Add a number",
                        gm.phrase_opts.include_number,
                        p,
                        |s| {
                            if let Some(ModalState::Generator(g)) = s.modal.as_mut() {
                                g.phrase_opts.include_number = !g.phrase_opts.include_number;
                                g.regenerate();
                            }
                        },
                    )),
            ),
    };

    let preview_copy = gm.preview.as_str().to_owned();
    let footer = footer_buttons(vec![
        kit::button("gen-close-btn", "Close", None, Tone::Ghost, p)
            .on_press(|s: &mut AppState| s.modal = None),
        kit::button(
            "gen-copy-btn",
            "Copy",
            Some(&glyphs::COPY),
            Tone::Primary,
            p,
        )
        .label("Copy Generated Password")
        .on_press_tx(move |s: &mut AppState, tx| {
            s.copy_secret_text(tx, &preview_copy, "Generated secret copied");
        }),
    ]);

    shell(
        "generator-modal",
        &glyphs::DICE,
        p.accent_fg,
        p.accent_soft,
        "Generator",
        Some("Cryptographically random, generated on this device"),
        500.0,
        None,
        col()
            .w_full()
            .gap(14.0)
            .child(mode_tabs)
            .child(preview)
            .child(options),
        footer,
        p,
    )
}

fn confirm_delete_modal(path: &str, p: Palette) -> El {
    let del_path = path.to_owned();
    let name = path.rsplit('/').next().unwrap_or(path);
    let footer = footer_buttons(vec![
        kit::button("delete-cancel-btn", "Cancel", None, Tone::Ghost, p)
            .on_press(|s: &mut AppState| s.modal = None),
        row()
            .key("delete-confirm-btn")
            .role("button")
            .label("Confirm Delete")
            .h(32.0)
            .pl(10.0)
            .pr(14.0)
            .gap(7.0)
            .center()
            .radius(RADIUS)
            .fill(p.danger)
            .hover_brightness(1.08)
            .press_brightness(0.92)
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut AppState| {
                s.request(WorkerRequest::DeleteEntry {
                    path: del_path.clone(),
                });
            })
            .child(icon(&glyphs::TRASH, 16.0).color(Color::WHITE))
            .child(text("Delete").font(font::LABEL).color(Color::WHITE)),
    ]);
    shell(
        "confirm-delete-modal",
        &glyphs::TRASH,
        p.danger,
        p.danger_soft,
        &format!("Delete “{name}”?"),
        Some(path),
        440.0,
        None,
        text(
            "The encrypted file is removed from your pass store. If the store is a git \
             repository you can still recover it from history.",
        )
        .font(font::BODY)
        .color(p.text_secondary)
        .wrap(),
        footer,
        p,
    )
}

fn rename_modal(ren: &RenameModal, p: Palette) -> El {
    let (title, glyph, action) = if ren.duplicate {
        ("Duplicate item", &glyphs::DUPLICATE, "Duplicate")
    } else {
        ("Move or rename", &glyphs::FOLDER_MOVE, "Move")
    };
    let body = col()
        .w_full()
        .gap(14.0)
        .child(
            row()
                .w_full()
                .h(34.0)
                .px(11.0)
                .gap(8.0)
                .center_y()
                .radius(RADIUS)
                .fill(p.input_bg)
                .border(1.0, p.border_subtle)
                .child(icon(&glyphs::FOLDER, 15.0).color(p.text_faint))
                .child(
                    text(ren.old_path.clone())
                        .font(font::MONO_SMALL)
                        .color(p.text_muted)
                        .truncate(),
                ),
        )
        .child(kit::field(
            "New path",
            "rename-path-input",
            &ren.new_path,
            "folder/name",
            p,
            |s: &mut AppState| match s.modal.as_mut() {
                Some(ModalState::Rename(r)) => &mut r.new_path,
                _ => &mut s.search,
            },
        ));
    let footer = footer_buttons(vec![
        kit::button("rename-cancel-btn", "Cancel", None, Tone::Ghost, p)
            .on_press(|s: &mut AppState| s.modal = None),
        kit::button(
            "rename-confirm-btn",
            action,
            Some(&glyphs::CHECK),
            Tone::Primary,
            p,
        )
        .label("Confirm")
        .on_press(|s: &mut AppState| {
            let Some(ModalState::Rename(r)) = s.modal.as_ref() else {
                return;
            };
            let old_path = r.old_path.clone();
            let new_path = r.new_path.text.trim().trim_start_matches('/').to_owned();
            let dup = r.duplicate;
            if new_path.is_empty() {
                s.set_toast("Destination path cannot be empty", true);
                return;
            }
            if dup {
                s.request(WorkerRequest::DuplicateEntry {
                    src_path: old_path,
                    dst_path: new_path,
                });
            } else {
                s.request(WorkerRequest::RenameEntry { old_path, new_path });
            }
        }),
    ]);
    shell(
        "rename-modal",
        glyph,
        p.accent_fg,
        p.accent_soft,
        title,
        Some("Folders are created as needed"),
        460.0,
        None,
        body,
        footer,
        p,
    )
}

fn settings_modal(s: &AppState, p: Palette) -> El {
    let theme = s.config.theme;
    let theme_seg = |key: &'static str, label: &str, glyph: &'static Icon, mode: ThemeMode| {
        kit::segment(key, label, Some(glyph), theme == mode, p).on_press(move |s: &mut AppState| {
            s.config.theme = mode;
            s.save_config();
        })
    };
    let clip = s.config.clipboard_clear_secs;
    let clip_seg = |secs: u64, label: &'static str| {
        kit::segment(
            format!("settings-clip-{secs}"),
            label,
            None,
            clip == secs,
            p,
        )
        .on_press(move |s: &mut AppState| {
            s.config.clipboard_clear_secs = secs;
            s.save_config();
        })
    };
    let lock = s.config.auto_lock_secs;
    let lock_seg = |secs: u64, label: &'static str| {
        kit::segment(
            format!("settings-lock-{secs}"),
            label,
            None,
            lock == secs,
            p,
        )
        .on_press(move |s: &mut AppState| {
            s.config.auto_lock_secs = secs;
            s.save_config();
        })
    };

    let vault = row()
        .w_full()
        .padding(12.0)
        .gap(12.0)
        .center_y()
        .radius(RADIUS_LG)
        .fill(p.input_bg)
        .border(1.0, p.border_subtle)
        .child(
            el().size(32.0, 32.0)
                .radius(RADIUS)
                .center()
                .fill(p.accent_soft)
                .child(icon(&glyphs::FOLDER, 16.0).color(p.accent_fg)),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(s.store_dir_display.clone())
                        .font(font::MONO_SMALL)
                        .color(p.text)
                        .truncate(),
                )
                .child(
                    text(format!(
                        "{} entries{}",
                        s.entries.len(),
                        if s.git_status.is_repo { " · git" } else { "" }
                    ))
                    .font(font::CAPTION)
                    .color(p.text_muted),
                ),
        )
        .child(
            kit::button(
                "settings-switch-vault-btn",
                "Switch…",
                None,
                Tone::Secondary,
                p,
            )
            .label("Switch or set up a vault")
            .on_press(|s: &mut AppState| s.open_onboarding(true)),
        );

    let mut body = col().w_full().gap(16.0).child(vault);
    if s.unlock.mode == UnlockMode::Keyring {
        body = body.child(keyring_callout(p));
    }
    let body = body
        .child(setting_block(
            "Appearance",
            "Follow the desktop or force a theme",
            kit::segmented(
                vec![
                    theme_seg(
                        "settings-theme-system",
                        "System",
                        &glyphs::MONITOR,
                        ThemeMode::System,
                    ),
                    theme_seg(
                        "settings-theme-light",
                        "Light",
                        &glyphs::SUN,
                        ThemeMode::Light,
                    ),
                    theme_seg(
                        "settings-theme-dark",
                        "Dark",
                        &glyphs::MOON,
                        ThemeMode::Dark,
                    ),
                ],
                p,
            ),
            p,
        ))
        .child(setting_block(
            "Clear clipboard after",
            "Copied secrets are wiped from the clipboard",
            kit::segmented(
                vec![
                    clip_seg(15, "15s"),
                    clip_seg(30, "30s"),
                    clip_seg(45, "45s"),
                    clip_seg(60, "60s"),
                    clip_seg(0, "Never"),
                ],
                p,
            ),
            p,
        ))
        .child(setting_block(
            "Auto-lock when idle",
            "Forget decrypted entries and flush gpg-agent",
            kit::segmented(
                vec![
                    lock_seg(60, "1 min"),
                    lock_seg(300, "5 min"),
                    lock_seg(900, "15 min"),
                    lock_seg(0, "Never"),
                ],
                p,
            ),
            p,
        ))
        .child(
            col()
                .w_full()
                .radius(RADIUS_LG)
                .border(1.0, p.border_subtle)
                .child(switch_row(
                    "settings-tray-btn",
                    "Keep running in the tray",
                    "Closing the window hides passGUI to the top bar",
                    s.config.close_to_tray,
                    p,
                    |s| {
                        s.config.close_to_tray = !s.config.close_to_tray;
                        s.save_config();
                    },
                ))
                .child(el().w_full().h(1.0).fill(p.divider))
                .child(switch_row(
                    "settings-start-bg-btn",
                    "Start in the background",
                    "Launch hidden in the tray instead of opening this window",
                    s.config.start_in_background,
                    p,
                    |s| {
                        s.config.start_in_background = !s.config.start_in_background;
                        s.save_config();
                    },
                ))
                .child(el().w_full().h(1.0).fill(p.divider))
                .child(switch_row(
                    "settings-lock-close-btn",
                    "Lock when the window closes",
                    "Wipes decrypted secrets from memory",
                    s.config.lock_on_close,
                    p,
                    |s| {
                        s.config.lock_on_close = !s.config.lock_on_close;
                        s.save_config();
                    },
                )),
        );
    let body = body
        .child(crate::ui::orkestia::settings_block(s, p))
        .child(browser_block(s, p))
        .child(passkeys_block(s, p))
        .child(updates_block(s, p));

    shell(
        "settings-modal",
        &glyphs::SLIDERS,
        p.text_secondary,
        p.control,
        "Settings",
        Some("Preferences are stored outside your vault"),
        520.0,
        None,
        body,
        footer_buttons(vec![
            kit::button("settings-close-btn", "Done", None, Tone::Primary, p)
                .on_press(|s: &mut AppState| s.modal = None),
        ]),
        p,
    )
}

fn keyring_modal(m: &KeyringModal, p: Palette) -> El {
    let para = |t: &str| {
        text(t.to_owned())
            .font(font::BODY)
            .color(p.text_secondary)
            .wrap()
    };
    let n = m.failures;
    let wrong = n > 0 && m.passphrase.text.is_empty();
    let field = kit::passphrase_input(
        KEYRING_PASSPHRASE_KEY,
        "Your GPG passphrase",
        &m.passphrase,
        "Type your GPG passphrase to confirm",
        wrong,
        p,
        |s: &mut AppState| match s.modal.as_mut() {
            Some(ModalState::Keyring(m)) => &mut m.passphrase,
            _ => &mut s.search,
        },
        AppState::submit_require_passphrase,
    )
    .key(format!("keyring-field-{n}"))
    .transition(Transition::none());
    let field = if n > 0 {
        field
            .sequence(Sequence::new(&SHAKE).release())
            .motion_intent(MotionIntent::JIGGLE)
    } else {
        field
    };

    let mut offer = col()
        .w_full()
        .gap(8.0)
        .padding(14.0)
        .radius(RADIUS_LG)
        .fill(p.input_bg)
        .border(1.0, p.border_subtle)
        .child(
            text("Ask for the passphrase instead")
                .font(font::BODY_STRONG)
                .color(p.text),
        )
        .child(
            text(if cfg!(target_os = "macos") {
                "passGUI deletes the copy saved in the Keychain for Touch ID and turns off \
                 gpg-agent's external cache. From then on it asks for your passphrase whenever \
                 it's locked, and other GPG tools (pass in a terminal, git signing) ask too."
            } else {
                "passGUI deletes the copy saved in the keyring and turns off gpg-agent's \
                 keyring cache. From then on it asks for your passphrase whenever it's locked, \
                 and other GPG tools (pass in a terminal, git signing) ask too."
            })
            .font(font::CAPTION)
            .color(p.text_muted)
            .wrap(),
        )
        .child(el().h(2.0))
        .child(field);
    if let Some(err) = &m.error {
        offer = offer.child(
            text(err.clone())
                .key("keyring-error")
                .role("alert")
                .font(font::CAPTION)
                .color(p.danger)
                .wrap(),
        );
    }

    let body = col()
        .w_full()
        .gap(12.0)
        .child(para(
            "Your GPG passphrase is saved in the desktop keyring, which opens when you log in. \
             gpg takes the passphrase from there without asking you.",
        ))
        .child(para(
            "So the vault is locked only while your computer is. Locking passGUI hides what's \
             on screen, and the next decrypt quietly unlocks it again.",
        ))
        .child(offer);

    let confirm = kit::button(
        "keyring-require-btn",
        if m.checking {
            "Checking…"
        } else {
            "Ask for passphrase"
        },
        Some(&glyphs::LOCK),
        Tone::Primary,
        p,
    )
    .label("Require Passphrase")
    .on_press(|s: &mut AppState| s.submit_require_passphrase());
    let footer = footer_buttons(vec![
        kit::button(
            "keyring-keep-btn",
            "Keep keyring unlock",
            None,
            Tone::Ghost,
            p,
        )
        .on_press(|s: &mut AppState| s.modal = None),
        confirm,
    ]);

    shell(
        "keyring-modal",
        &glyphs::ALERT,
        p.warning,
        p.warning_soft,
        "Your desktop keyring unlocks this vault",
        Some("It unlocks whenever your session does"),
        500.0,
        None,
        body,
        footer,
        p,
    )
}

/// Settings' warning that the desktop keyring unlocks the vault.
/// A card with a glyph, a line of status and a caption, and controls on the right.
fn status_card(
    key: impl Into<String>,
    glyph: &'static Icon,
    status: &str,
    caption: &str,
    controls: El,
    p: Palette,
) -> El {
    row()
        .key(key)
        .w_full()
        .padding(12.0)
        .gap(12.0)
        .center_y()
        .radius(RADIUS_LG)
        .fill(p.input_bg)
        .border(1.0, p.border_subtle)
        .child(
            el().size(32.0, 32.0)
                .radius(RADIUS)
                .center()
                .fill(p.accent_soft)
                .child(icon(glyph, 16.0).color(p.accent_fg)),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(status.to_owned())
                        .font(font::BODY_STRONG)
                        .color(p.text)
                        .wrap(),
                )
                .child(
                    text(caption.to_owned())
                        .font(font::CAPTION)
                        .color(p.text_muted)
                        .wrap(),
                ),
        )
        .child(controls)
}

/// Settings → Browser integration: which browsers may start passGUI's extension host.
fn browser_block(s: &AppState, p: Palette) -> El {
    let setup = &s.browser_setup;
    let status = if !setup.registered.is_empty() {
        format!("Set up for {}", setup.registered.join(", "))
    } else if setup.detected.is_empty() {
        "No supported browser found".to_owned()
    } else {
        format!("Not set up · found {}", setup.detected.join(", "))
    };
    let caption = if !setup.host_installed {
        "passgui-native-host isn't installed next to passGUI. Install passGUI from its package, or \
         build it with cargo."
    } else if setup.registered.is_empty() {
        "Install, then add passGUI's extension to the browser (see the README)."
    } else {
        "Passkeys and logins reach the browser through passGUI's extension. Install again after \
         moving passGUI."
    };
    let mut controls = row().gap(6.0).center_y();
    if setup.host_installed && !setup.detected.is_empty() {
        let label = if setup.registered.is_empty() {
            "Install"
        } else {
            "Reinstall"
        };
        controls = controls.child(
            kit::button(
                "settings-browser-install-btn",
                label,
                None,
                Tone::Secondary,
                p,
            )
            .label("Let browsers reach passGUI")
            .on_press(|s: &mut AppState| s.install_browser_hosts()),
        );
    }
    if !setup.registered.is_empty() {
        controls = controls.child(
            kit::button(
                "settings-browser-remove-btn",
                "Remove",
                None,
                Tone::Ghost,
                p,
            )
            .label("Stop browsers reaching passGUI")
            .on_press(|s: &mut AppState| s.uninstall_browser_hosts()),
        );
    }
    let mut cards = col().w_full().gap(8.0).child(status_card(
        "settings-browser-card",
        &glyphs::GLOBE,
        &status,
        caption,
        controls,
        p,
    ));
    for fp in &setup.flatpak {
        use crate::browser::flatpak::FlatpakState;
        let app_id = fp.app_id;
        let (fp_status, fp_caption, setup_btn, show_remove) = match fp.state {
            FlatpakState::Proxy { registered: true } => (
                format!("{} · enabled via proxy", fp.name),
                "No sandbox override needed; shares ~/.mozilla/native-messaging-hosts with native Firefox.",
                None,
                true,
            ),
            FlatpakState::Proxy { registered: false } => (
                format!("{} · uses native messaging proxy", fp.name),
                "No sandbox override needed; uses the host manifest.",
                Some("Set up…"),
                false,
            ),
            FlatpakState::Enabled => (
                format!("{} · enabled", fp.name),
                "Read-only socket and relay. Start passGUI before opening, or restart the browser \
                 after changes.",
                None,
                true,
            ),
            FlatpakState::NeedsUpdate => (
                format!("{} · update override", fp.name),
                if setup.relay_installed {
                    "Manifest exists, but read-only socket/relay override tokens are missing."
                } else {
                    "passgui-native-relay isn't installed next to passGUI. Install passGUI from \
                     its package, or build it with cargo."
                },
                setup.relay_installed.then_some("Update…"),
                true,
            ),
            FlatpakState::NotEnabled => (
                format!("{} · not enabled", fp.name),
                if setup.relay_installed {
                    "Sandboxed Flatpak. Requires a read-only override for passGUI's socket and relay."
                } else {
                    "passgui-native-relay isn't installed next to passGUI. Install passGUI from \
                     its package, or build it with cargo."
                },
                setup.relay_installed.then_some("Set up…"),
                false,
            ),
        };
        let mut fp_controls = row().gap(6.0).center_y();
        if let Some(btn_label) = setup_btn {
            fp_controls = fp_controls.child(
                kit::button(
                    format!("settings-flatpak-setup-{app_id}"),
                    btn_label,
                    None,
                    Tone::Secondary,
                    p,
                )
                .label(format!("Review sandbox override for {}", fp.name))
                .on_press(move |s: &mut AppState| s.open_flatpak_confirm(app_id)),
            );
        }
        if show_remove {
            fp_controls = fp_controls.child(
                kit::button(
                    format!("settings-flatpak-remove-{app_id}"),
                    "Remove",
                    None,
                    Tone::Ghost,
                    p,
                )
                .label(format!("Remove passGUI integration from {}", fp.name))
                .on_press(move |s: &mut AppState| s.uninstall_flatpak_browser(app_id)),
            );
        }
        cards = cards.child(status_card(
            format!("settings-flatpak-card-{app_id}"),
            &glyphs::SHIELD,
            &fp_status,
            fp_caption,
            fp_controls,
            p,
        ));
    }
    setting_block(
        "Browser integration",
        "Chrome, Chromium, Brave, Edge, Vivaldi and Firefox",
        cards,
        p,
    )
}

/// Settings → Passkeys: import, export, and rebuilding the site index.
fn passkeys_block(s: &AppState, p: Palette) -> El {
    let known = s.passkey_paths().len();
    let status = match s.passkey_job {
        Some(job) => job.to_owned(),
        None if known == 1 => "1 passkey in this vault".to_owned(),
        None => format!("{known} passkeys in this vault"),
    };
    let caption = "Counted from what passGUI has opened. Rebuild the index to find passkeys added \
                   on another computer; it decrypts every entry once.";
    let controls = if s.passkey_job.is_some() {
        row()
    } else {
        row()
            .gap(6.0)
            .center_y()
            .child(
                kit::button(
                    "settings-passkeys-import-btn",
                    "Import…",
                    Some(&glyphs::PULL),
                    Tone::Secondary,
                    p,
                )
                .label("Import passkeys from Bitwarden, KeePassXC or a CXF file")
                .on_press_tx(|_s: &mut AppState, tx| {
                    let options = FileDialogOptions {
                        title: "Import passkeys".into(),
                        ..FileDialogOptions::new()
                    }
                    .filter("Bitwarden, KeePassXC or CXF export", &["json", "passkey"])
                    .add_to_recent(false);
                    tx.open_file(options, |s: &mut AppState, result, _tx| match result {
                        Ok(Some(path)) => s.open_import_file(&path),
                        Ok(None) => {}
                        Err(e) => s.set_toast(format!("No file dialog: {e}"), true),
                    });
                }),
            )
            .child(
                kit::button(
                    "settings-passkeys-export-btn",
                    "Export…",
                    Some(&glyphs::PUSH),
                    Tone::Secondary,
                    p,
                )
                .label("Export passkeys to a file")
                .on_press(|s: &mut AppState| {
                    s.modal = Some(ModalState::ExportPasskeys { single: None })
                }),
            )
            .child(
                kit::icon_button(
                    "settings-passkeys-rebuild-btn",
                    &glyphs::REFRESH,
                    "Rebuild index",
                    p,
                )
                .on_press(|s: &mut AppState| s.rebuild_site_index()),
            )
    };
    setting_block(
        "Passkeys",
        "Move passkeys between passGUI and other password managers",
        status_card(
            "settings-passkeys-card",
            &glyphs::SHIELD,
            &status,
            caption,
            controls,
            p,
        ),
        p,
    )
}

/// Closing an import, export, or Flatpak confirmation opened from Settings goes back to Settings.
fn back_to_settings(s: &mut AppState) {
    s.modal = match s.modal {
        Some(ModalState::ImportPasskeys(_))
        | Some(ModalState::ExportPasskeys { single: None })
        | Some(ModalState::ConfirmFlatpakBrowser(_)) => Some(ModalState::Settings),
        _ => None,
    };
}

fn confirm_flatpak_browser_modal(
    status: &crate::browser::flatpak::FlatpakStatus,
    p: Palette,
) -> El {
    let uses_proxy = matches!(
        status.state,
        crate::browser::flatpak::FlatpakState::Proxy { .. }
    );
    let title = format!("Allow {}?", status.name);
    let mut body = col().w_full().gap(12.0);

    if uses_proxy {
        body = body.child(
            text(format!(
                "This Firefox Flatpak already has the native messaging proxy enabled. passGUI \
                 will write only the host manifest at {} (shared with native Firefox if \
                 installed) and will not change any Flatpak sandbox override.",
                status.manifest_path.display()
            ))
            .font(font::CAPTION)
            .color(p.text_secondary)
            .wrap(),
        );
    } else {
        let diff_box = col()
            .key("flatpak-override-diff")
            .w_full()
            .padding(12.0)
            .gap(6.0)
            .radius(RADIUS_LG)
            .fill(p.input_bg)
            .border(1.0, p.border_subtle)
            .child(
                text(format!("{}", status.override_path.display()))
                    .font(font::MONO_SMALL)
                    .color(p.text_muted)
                    .truncate(),
            )
            .child(
                text(status.override_diff.clone())
                    .font(font::MONO_SMALL)
                    .color(p.text)
                    .wrap(),
            )
            .child(
                text(format!("Manifest: {}", status.manifest_path.display()))
                    .font(font::CAPTION)
                    .color(p.text_faint)
                    .wrap(),
            );
        body = body.child(diff_box);
    }

    let capabilities = col()
        .w_full()
        .padding(12.0)
        .gap(6.0)
        .radius(RADIUS_LG)
        .fill(p.warning_soft)
        .border(1.0, p.warning.alpha(0.35))
        .child(
            text("What this browser can ask passGUI for")
                .font(font::BODY_STRONG)
                .color(p.text),
        )
        .child(
            text(
                "• Matching logins for a site (without unlocking): entry path, name, folder, \
                 username, and whether a one-time code exists.\n\
                 • Fill & copy (when unlocked, no second click): username, password, and current \
                 one-time code. If locked, a fill waits and completes on the next unlock.\n\
                 • Passkeys: always requires your explicit click in passGUI's window.",
            )
            .font(font::CAPTION)
            .color(p.text_secondary)
            .wrap(),
        );

    let boundaries = col()
        .w_full()
        .gap(4.0)
        .child(
            text("Not shared with this browser")
                .font(font::BODY_STRONG)
                .color(p.text),
        )
        .child(
            text(
                "Your password store files, GPG keys / gpg-agent, ~/.config/passgui/sites.json, \
                 and host command execution (flatpak-spawn is never enabled). Start passGUI \
                 before opening this browser, or restart the browser once after enabling. You \
                 still install the extension yourself in the browser.",
            )
            .font(font::CAPTION)
            .color(p.text_muted)
            .wrap(),
        );

    body = body.child(capabilities).child(boundaries);

    let confirm_label = if uses_proxy {
        "Install manifest"
    } else {
        "Apply override & install"
    };
    let buttons = vec![
        kit::button("flatpak-confirm-cancel-btn", "Cancel", None, Tone::Ghost, p)
            .on_press(back_to_settings),
        kit::button(
            "flatpak-confirm-apply-btn",
            confirm_label,
            None,
            Tone::Primary,
            p,
        )
        .on_press(|s: &mut AppState| s.confirm_install_flatpak_browser()),
    ];

    shell_closing(
        "confirm-flatpak-browser-modal",
        (&glyphs::SHIELD, p.accent_fg, p.accent_soft),
        &title,
        Some(status.app_id),
        540.0,
        None,
        body,
        footer_buttons(buttons),
        p,
        back_to_settings,
    )
}

fn import_passkeys_modal(pv: &ImportPreview, p: Palette) -> El {
    let n = pv.importable();
    let mut list = col().w_full().gap(6.0);
    for (i, item) in pv.items.iter().enumerate() {
        let pk = &item.found.passkey;
        let who = match &pk.user_name {
            Some(user) => format!("{user} · {}", pk.rp_id),
            None => pk.rp_id.clone(),
        };
        let (place, place_color) = match (&item.duplicate_of, &item.target) {
            (Some(path), _) => (
                format!("Already in passGUI ({path}): skipped"),
                p.text_faint,
            ),
            (None, ImportTarget::Attach(path)) => (format!("Added to {path}"), p.text_muted),
            (None, ImportTarget::NewEntry(path)) => (format!("New entry {path}"), p.text_muted),
        };
        let mut info = col()
            .grow(1.0)
            .min_w(0.0)
            .gap(1.0)
            .child(text(who).font(font::BODY_STRONG).color(p.text).truncate())
            .child(
                text(place)
                    .font(font::CAPTION)
                    .color(place_color)
                    .truncate(),
            );
        if let Some(warning) = &item.found.warning {
            info = info.child(
                text(warning.clone())
                    .font(font::CAPTION)
                    .color(p.warning)
                    .wrap(),
            );
        }
        list = list.child(
            row()
                .key(format!("import-passkey-{i}"))
                .w_full()
                .px(12.0)
                .py(9.0)
                .gap(10.0)
                .center_y()
                .radius(RADIUS)
                .fill(p.input_bg)
                .border(1.0, p.border_subtle)
                .child(
                    icon(&glyphs::SHIELD, 16.0).color(if item.duplicate_of.is_some() {
                        p.text_faint
                    } else {
                        p.accent_fg
                    }),
                )
                .child(info),
        );
    }
    let mut body = col().w_full().gap(12.0).child(list);
    if !pv.skipped.is_empty() {
        let mut skipped = col()
            .w_full()
            .gap(4.0)
            .child(kit::overline("Not imported", p));
        for (i, sk) in pv.skipped.iter().enumerate() {
            skipped = skipped.child(
                row()
                    .key(format!("import-skipped-{i}"))
                    .w_full()
                    .gap(8.0)
                    .child(icon(&glyphs::ALERT, 14.0).color(p.warning))
                    .child(
                        text(format!("{}: {}", sk.what, sk.why))
                            .font(font::CAPTION)
                            .color(p.text_muted)
                            .wrap(),
                    ),
            );
        }
        body = body.child(skipped);
    }
    body = body.child(
        text("The file you chose isn't encrypted: delete it once the import is done.")
            .font(font::CAPTION)
            .color(p.text_muted)
            .wrap(),
    );
    let mut buttons = vec![
        kit::button("import-passkeys-cancel-btn", "Cancel", None, Tone::Ghost, p)
            .on_press(back_to_settings),
    ];
    if n > 0 {
        let label = if n == 1 {
            "Import 1 passkey".to_owned()
        } else {
            format!("Import {n} passkeys")
        };
        buttons.push(
            kit::button(
                "import-passkeys-confirm-btn",
                &label,
                Some(&glyphs::PULL),
                Tone::Primary,
                p,
            )
            .on_press(|s: &mut AppState| s.confirm_import()),
        );
    }
    let subtitle = format!("{} · {}", pv.file_name, pv.format.name());
    shell_closing(
        "import-passkeys-modal",
        (&glyphs::PULL, p.accent_fg, p.accent_soft),
        "Import passkeys",
        Some(&subtitle),
        520.0,
        None,
        body,
        footer_buttons(buttons),
        p,
        back_to_settings,
    )
}

fn export_passkeys_modal(s: &AppState, single: Option<&str>, p: Palette) -> El {
    let paths: Vec<String> = match single {
        Some(path) => vec![path.to_owned()],
        None => s.passkey_paths(),
    };
    let n = paths.len();
    let subtitle = match single {
        Some(path) => path.to_owned(),
        None if n == 1 => "1 passkey".to_owned(),
        None => format!("{n} passkeys"),
    };
    let warning = row()
        .key("export-passkeys-warning")
        .w_full()
        .padding(12.0)
        .gap(12.0)
        .radius(RADIUS_LG)
        .fill(p.warning_soft)
        .border(1.0, p.warning.alpha(0.35))
        .child(icon(&glyphs::ALERT, 18.0).color(p.warning))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text("The file isn't encrypted")
                        .font(font::BODY_STRONG)
                        .color(p.text),
                )
                .child(
                    text(
                        "Anyone who reads it can sign in as you on these sites. passGUI makes it \
                         readable by you only; import it where it's going, then delete it.",
                    )
                    .font(font::CAPTION)
                    .color(p.text_secondary)
                    .wrap(),
                ),
        );
    let format = if single.is_some() {
        "Saved as a KeePassXC .passkey file."
    } else {
        "Saved in the FIDO Credential Exchange Format (CXF 1.0), as one .json file. Passkeys \
         added on another computer are included once Rebuild index has read them."
    };
    let body = col()
        .w_full()
        .gap(12.0)
        .child(warning)
        .child(text(format).font(font::CAPTION).color(p.text_muted).wrap());
    let (file_name, filter_name, ext) = match single {
        Some(path) => (
            format!("{}.passkey", path.rsplit('/').next().unwrap_or("passkey")),
            "KeePassXC passkey",
            "passkey",
        ),
        None => ("passgui-passkeys.json".to_owned(), "CXF (JSON)", "json"),
    };
    let mut buttons = vec![
        kit::button("export-passkeys-cancel-btn", "Cancel", None, Tone::Ghost, p)
            .on_press(back_to_settings),
    ];
    if n > 0 {
        buttons.push(
            kit::button(
                "export-passkeys-save-btn",
                "Save file…",
                Some(&glyphs::PUSH),
                Tone::Primary,
                p,
            )
            .on_press_tx(move |_s: &mut AppState, tx| {
                let paths = paths.clone();
                let options = FileDialogOptions {
                    title: "Save passkeys (unencrypted)".into(),
                    file_name: Some(file_name.clone()),
                    ..FileDialogOptions::new()
                }
                .filter(filter_name, &[ext])
                .add_to_recent(false);
                tx.save_file(options, move |s: &mut AppState, result, _tx| match result {
                    Ok(Some(dest)) => s.export_passkeys(dest, paths),
                    Ok(None) => {}
                    Err(e) => s.set_toast(format!("No file dialog: {e}"), true),
                });
            }),
        );
    }
    shell_closing(
        "export-passkeys-modal",
        (&glyphs::PUSH, p.warning, p.warning_soft),
        if single.is_some() {
            "Export this passkey"
        } else {
            "Export passkeys"
        },
        Some(&subtitle),
        460.0,
        None,
        body,
        footer_buttons(buttons),
        p,
        back_to_settings,
    )
}

fn keyring_callout(p: Palette) -> El {
    row()
        .key("settings-keyring-callout")
        .w_full()
        .padding(12.0)
        .gap(12.0)
        .center_y()
        .radius(RADIUS_LG)
        .fill(p.warning_soft)
        .border(1.0, p.warning.alpha(0.35))
        .child(icon(&glyphs::ALERT, 18.0).color(p.warning))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text("Your desktop keyring unlocks this vault")
                        .font(font::BODY_STRONG)
                        .color(p.text),
                )
                .child(
                    text(
                        "Locking hides the screen; the vault stays open until your computer locks.",
                    )
                    .font(font::CAPTION)
                    .color(p.text_muted)
                    .wrap(),
                ),
        )
        .child(
            kit::button("settings-keyring-btn", "Review", None, Tone::Secondary, p)
                .label("Review keyring unlock")
                .on_press(|s: &mut AppState| s.open_keyring_modal()),
        )
}

fn setting_block(title: &str, hint: &str, control: El, p: Palette) -> El {
    col()
        .w_full()
        .gap(8.0)
        .child(
            col()
                .gap(1.0)
                .child(text(title.to_owned()).font(font::BODY_STRONG).color(p.text))
                .child(
                    text(hint.to_owned())
                        .font(font::CAPTION)
                        .color(p.text_muted),
                ),
        )
        .child(control)
}

fn switch_row(
    key: &'static str,
    title: &str,
    hint: &str,
    on: bool,
    p: Palette,
    f: impl Fn(&mut AppState) + 'static,
) -> El {
    row()
        .w_full()
        .px(14.0)
        .py(11.0)
        .gap(12.0)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .child(text(title.to_owned()).font(font::BODY_STRONG).color(p.text))
                .child(
                    text(hint.to_owned())
                        .font(font::CAPTION)
                        .color(p.text_muted),
                ),
        )
        .child(kit::switch(key, on, title, p).on_press(f))
}

#[allow(clippy::too_many_arguments)]
fn stepper_row(
    label: &str,
    unit: &str,
    val: usize,
    dec_key: &'static str,
    inc_key: &'static str,
    p: Palette,
    on_dec: impl Fn(&mut AppState) + 'static,
    on_inc: impl Fn(&mut AppState) + 'static,
) -> El {
    let step = |key: &'static str, glyph: &'static Icon, label: &str| {
        row()
            .key(key)
            .role("button")
            .label(label.to_owned())
            .size(32.0, 30.0)
            .center()
            .hover_fill(p.ghost_hover)
            .press_fill(p.ghost_press)
            .cursor(Cursor::Pointer)
            .child(icon(glyph, 15.0).color(p.text_secondary))
    };
    row()
        .w_full()
        .gap(12.0)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .gap(1.0)
                .child(text(label.to_owned()).font(font::BODY_STRONG).color(p.text))
                .child(
                    text(unit.to_owned())
                        .font(font::CAPTION)
                        .color(p.text_muted),
                ),
        )
        .child(
            row()
                .h(32.0)
                .center_y()
                .radius(RADIUS)
                .fill(p.input_bg)
                .border(1.0, p.border)
                .clip_rounded(RADIUS)
                .child(step(dec_key, &glyphs::MINUS, "Decrease").on_press(on_dec))
                .child(
                    row()
                        .w(44.0)
                        .h_full()
                        .center()
                        .border_sides([0.0, 1.0, 0.0, 1.0], p.border_subtle)
                        .child(
                            text(val.to_string())
                                .font(font::COUNT.lh(0.0))
                                .color(p.text),
                        ),
                )
                .child(step(inc_key, &glyphs::PLUS, "Increase").on_press(on_inc)),
        )
}

fn chip(
    key: &'static str,
    label: &'static str,
    active: bool,
    p: Palette,
    f: impl Fn(&mut AppState) + 'static,
) -> El {
    let mut c = row()
        .key(key)
        .role("checkbox")
        .label(label)
        .checked(active)
        .grow(1.0)
        .h(32.0)
        .px(10.0)
        .gap(6.0)
        .center()
        .radius(RADIUS)
        .cursor(Cursor::Pointer)
        .on_press(f);
    c = if active {
        c.fill(p.accent_soft)
            .border(1.0, p.accent.alpha(0.55))
            .child(icon(&glyphs::CHECK, 14.0).color(p.accent_fg))
    } else {
        c.fill(Color::TRANSPARENT)
            .hover_fill(p.ghost_hover)
            .border(1.0, p.border)
    };
    c.child(
        text(label)
            .font(font::LABEL)
            .color(if active { p.text } else { p.text_muted }),
    )
}

fn backdrop(card: El, p: Palette, (window_w, window_h): (f32, f32), key: &'static str) -> El {
    el().key(key)
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .center()
        .fill(p.modal_backdrop)
        .child(
            card.max_w((window_w - 2.0 * MODAL_MARGIN).max(280.0))
                .max_h((window_h - 2.0 * MODAL_MARGIN).max(160.0)),
        )
}

/// One option in a list the user picks from: an account to sign in with, or where to save.
fn choice(
    key: String,
    glyph: &'static Icon,
    title: &str,
    caption: &str,
    selected: bool,
    p: Palette,
) -> El {
    let mut r = row()
        .key(key)
        .role("radio")
        .label(title.to_owned())
        .checked(selected)
        .w_full()
        .padding(10.0)
        .gap(10.0)
        .center_y()
        .radius(RADIUS)
        .cursor(Cursor::Pointer)
        .border(1.0, if selected { p.accent } else { p.border_subtle });
    r = if selected {
        r.fill(p.accent_soft)
    } else {
        r.fill(p.input_bg).hover_fill(p.ghost_hover)
    };
    r.child(icon(glyph, 16.0).color(if selected { p.accent_fg } else { p.text_muted }))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(title.to_owned())
                        .font(font::BODY_STRONG)
                        .color(p.text)
                        .truncate(),
                )
                .child(
                    text(caption.to_owned())
                        .font(font::CAPTION)
                        .color(p.text_muted)
                        .truncate(),
                ),
        )
}

/// A browser's passkey request, over everything else until it's answered. Closing it, or
/// Escape, denies the request.
pub fn passkey_prompt_overlay(s: &AppState, p: Palette, window: (f32, f32)) -> Option<El> {
    let prompt = s.passkey_prompt.as_ref()?;
    let site = registrable_domain(&prompt.rp_id)
        .unwrap_or(&prompt.rp_id)
        .to_owned();
    let mut body = col().w_full().gap(8.0);
    let (title, approve, approve_glyph) = match &prompt.kind {
        PromptKind::SignIn {
            accounts, selected, ..
        } => {
            body = body.child(kit::field_label("Sign in as", p));
            for (i, a) in accounts.iter().enumerate() {
                body = body.child(
                    choice(
                        format!("passkey-account-{i}"),
                        &glyphs::USER,
                        &a.user_name,
                        &a.path,
                        i == *selected,
                        p,
                    )
                    .on_press(move |s: &mut AppState| s.select_passkey_option(i)),
                );
            }
            (format!("Sign in to {site}?"), "Sign in", &glyphs::KEY)
        }
        PromptKind::Create(np) => {
            let account = np
                .user_name
                .as_deref()
                .or(np.user_display_name.as_deref())
                .unwrap_or("your account");
            let mut account_line = account.to_owned();
            if let (Some(n), Some(d)) = (&np.user_name, &np.user_display_name)
                && n != d
            {
                account_line = format!("{n} ({d})");
            }
            body = body
                .child(kit::field_label("Account", p))
                .child(
                    text(account_line)
                        .key("passkey-new-account")
                        .font(font::BODY_STRONG)
                        .color(p.text)
                        .truncate(),
                )
                .child(el().h(4.0))
                .child(kit::field_label("Save it in", p));
            for (i, t) in np.targets.iter().enumerate() {
                let (glyph, title) = match t {
                    CreateTarget::Attach(path) => (
                        &glyphs::KEY,
                        format!("Add to {}", path.rsplit('/').next().unwrap_or(path)),
                    ),
                    CreateTarget::NewEntry(_) => {
                        (&glyphs::FOLDER, "A new passkey entry".to_owned())
                    }
                };
                body = body.child(
                    choice(
                        format!("passkey-target-{i}"),
                        glyph,
                        &title,
                        t.path(),
                        i == np.selected,
                        p,
                    )
                    .on_press(move |s: &mut AppState| s.select_passkey_option(i)),
                );
            }
            (
                format!("Save a passkey for {site}?"),
                "Save passkey",
                &glyphs::SHIELD,
            )
        }
        PromptKind::Excluded { path } => {
            body = body.child(
                text(format!(
                    "passGUI already holds a passkey for this account, in {path}. Telling the \
                     site lets it show that this account is set up."
                ))
                .font(font::BODY)
                .color(p.text_secondary)
                .wrap(),
            );
            (
                format!("Already saved for {site}"),
                "Tell the site",
                &glyphs::CHECK,
            )
        }
    };
    if s.unlock.mode == UnlockMode::NoPassphrase {
        body = body.child(
            text("Your GPG key has no passphrase, so approving here is the only check the site gets.")
                .key("passkey-weak-uv")
                .font(font::CAPTION)
                .color(p.warning)
                .wrap(),
        );
    }
    let mut buttons = Vec::new();
    if !matches!(prompt.kind, PromptKind::Excluded { .. }) {
        buttons.push(
            kit::button(
                "passkey-fallback-btn",
                "Use another device",
                None,
                Tone::Ghost,
                p,
            )
            .on_press(|s: &mut AppState| s.passkey_fallback()),
        );
    }
    buttons.push(
        kit::button("passkey-deny-btn", "Deny", None, Tone::Secondary, p)
            .on_press(|s: &mut AppState| s.deny_passkey()),
    );
    buttons.push(
        kit::button(
            "passkey-approve-btn",
            approve,
            Some(approve_glyph),
            Tone::Primary,
            p,
        )
        .on_press(|s: &mut AppState| s.approve_passkey()),
    );
    let card = shell_closing(
        "passkey-prompt",
        (&glyphs::SHIELD, p.accent_fg, p.accent_soft),
        &title,
        Some(&prompt.origin),
        440.0,
        None,
        body,
        footer_buttons(buttons),
        p,
        |s| s.deny_passkey(),
    );
    Some(backdrop(card, p, window, "passkey-backdrop"))
}

fn rename_passkey_modal(m: &RenamePasskeyModal, p: Palette) -> El {
    let body = col()
        .w_full()
        .gap(10.0)
        .child(kit::field(
            "Account name",
            "rename-passkey-input",
            &m.name,
            "name shown for this passkey",
            p,
            |s: &mut AppState| match s.modal.as_mut() {
                Some(ModalState::RenamePasskey(r)) => &mut r.name,
                _ => &mut s.search,
            },
        ))
        .child(
            text("Only passGUI shows this name; the site keeps its own.")
                .font(font::CAPTION)
                .color(p.text_muted)
                .wrap(),
        );
    let footer = footer_buttons(vec![
        kit::button("rename-passkey-cancel-btn", "Cancel", None, Tone::Ghost, p)
            .on_press(|s: &mut AppState| s.modal = None),
        kit::button(
            "rename-passkey-confirm-btn",
            "Rename",
            Some(&glyphs::CHECK),
            Tone::Primary,
            p,
        )
        .on_press(|s: &mut AppState| s.rename_passkey()),
    ]);
    shell(
        "rename-passkey-modal",
        &glyphs::SHIELD,
        p.accent_fg,
        p.accent_soft,
        "Rename passkey",
        Some(&m.path),
        440.0,
        None,
        body,
        footer,
        p,
    )
}

fn confirm_delete_passkey_modal(path: &str, p: Palette) -> El {
    let del_path = path.to_owned();
    let footer = footer_buttons(vec![
        kit::button("delete-passkey-cancel-btn", "Cancel", None, Tone::Ghost, p)
            .on_press(|s: &mut AppState| s.modal = None),
        kit::button(
            "delete-passkey-confirm-btn",
            "Delete passkey",
            Some(&glyphs::TRASH),
            Tone::Danger,
            p,
        )
        .on_press(move |s: &mut AppState| s.delete_passkey(&del_path)),
    ]);
    shell(
        "confirm-delete-passkey-modal",
        &glyphs::TRASH,
        p.danger,
        p.danger_soft,
        "Delete this passkey?",
        Some(path),
        440.0,
        None,
        text(
            "You won't be able to sign in with it. The site still lists it: remove it in the \
             site's security settings too. A git store keeps it in its history.",
        )
        .font(font::BODY)
        .color(p.text_secondary)
        .wrap(),
        footer,
        p,
    )
}

fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    if bytes as f64 >= MIB {
        format!("{:.1} MiB", bytes as f64 / MIB)
    } else if bytes as f64 >= KIB {
        format!("{:.1} KiB", bytes as f64 / KIB)
    } else {
        format!("{bytes} B")
    }
}

fn close_update_modal(s: &mut AppState) {
    s.cancel_update_before_lock();
    s.modal = None;
}

/// Settings → Updates: installed version/package, Check now, opt-in daily checks (hidden for
/// source builds, disabled without an update key), last check status, and Retry on error.
fn updates_block(s: &AppState, p: Palette) -> El {
    use crate::update::worker::{InstallPhase, UpdateStatus};

    let has_key = s.update.has_key();
    let is_source = s.update.package.is_source();
    let status_heading = format!("v{} · {}", s.update.installed, s.update.package.label());

    let (caption, is_error, show_retry, show_open) = match &s.update.status {
        UpdateStatus::Unavailable(reason) => (reason.to_string(), false, false, false),
        UpdateStatus::Idle => {
            let msg = match s.update.persisted.last_check_ok_unix {
                Some(_) => {
                    "Checked previously. Click Check now to check GitHub Releases.".to_owned()
                }
                None => "Checks GitHub Releases over HTTPS without credentials or vault data."
                    .to_owned(),
            };
            (msg, false, false, false)
        }
        UpdateStatus::Checking => ("Checking GitHub Releases…".to_owned(), false, false, false),
        UpdateStatus::UpToDate { .. } => (
            format!("passGUI {} is up to date.", s.update.installed),
            false,
            false,
            false,
        ),
        UpdateStatus::Available(u) => (
            format!("Version {} is available.", u.manifest.version),
            false,
            false,
            true,
        ),
        UpdateStatus::Downloading {
            update,
            downloaded,
            total,
            ..
        } => (
            format!(
                "Downloading {} ({} / {})…",
                update.manifest.version,
                format_bytes(*downloaded),
                format_bytes(*total)
            ),
            false,
            false,
            true,
        ),
        UpdateStatus::Ready { update, .. } => (
            format!("Version {} is verified and ready.", update.manifest.version),
            false,
            false,
            true,
        ),
        UpdateStatus::Installing { update, phase, .. } => {
            let step = match phase {
                InstallPhase::WaitingForIdle => "Waiting for vault work to finish…",
                InstallPhase::LockingVault => "Locking vault and clearing clipboard…",
                InstallPhase::Swapping => "Installing update…",
            };
            (
                format!("Updating to {}: {step}", update.manifest.version),
                false,
                false,
                true,
            )
        }
        UpdateStatus::Failed { reason, available } => {
            (reason.clone(), true, true, available.is_some())
        }
    };

    let check_disabled = !has_key || s.update.status.is_busy();
    let mut controls = row().gap(6.0).center_y();
    if show_open {
        controls = controls.child(
            kit::button(
                "settings-update-open-btn",
                "View update…",
                None,
                Tone::Primary,
                p,
            )
            .on_press(|s: &mut AppState| s.modal = Some(ModalState::Update)),
        );
    }
    if show_retry && has_key {
        controls = controls.child(
            kit::button(
                "settings-update-retry-btn",
                "Retry",
                Some(&glyphs::REFRESH),
                Tone::Secondary,
                p,
            )
            .on_press(|s: &mut AppState| s.check_for_updates()),
        );
    }
    if check_disabled {
        controls = controls.child(
            row()
                .key("settings-update-check-btn")
                .role("button")
                .label("Check now (unavailable)")
                .h(32.0)
                .px(12.0)
                .center()
                .radius(RADIUS)
                .fill(p.control)
                .border(1.0, p.border_subtle)
                .child(
                    text(if matches!(s.update.status, UpdateStatus::Checking) {
                        "Checking…"
                    } else {
                        "Check now"
                    })
                    .font(font::LABEL)
                    .color(p.text_faint),
                ),
        );
    } else {
        controls = controls.child(
            kit::button(
                "settings-update-check-btn",
                "Check now",
                Some(&glyphs::REFRESH),
                Tone::Secondary,
                p,
            )
            .on_press(|s: &mut AppState| s.check_for_updates()),
        );
    }

    let mut card = col().w_full().gap(8.0).child(
        row()
            .key("settings-updates-card")
            .w_full()
            .padding(12.0)
            .gap(12.0)
            .center_y()
            .radius(RADIUS_LG)
            .fill(p.input_bg)
            .border(
                1.0,
                if is_error {
                    p.danger.alpha(0.45)
                } else {
                    p.border_subtle
                },
            )
            .child(
                el().size(32.0, 32.0)
                    .radius(RADIUS)
                    .center()
                    .fill(if is_error {
                        p.danger_soft
                    } else {
                        p.accent_soft
                    })
                    .child(
                        icon(
                            if is_error {
                                &glyphs::ALERT
                            } else {
                                &glyphs::PULL
                            },
                            16.0,
                        )
                        .color(if is_error {
                            p.danger
                        } else {
                            p.accent_fg
                        }),
                    ),
            )
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(2.0)
                    .child(
                        text(status_heading)
                            .key("settings-updates-version")
                            .font(font::BODY_STRONG)
                            .color(p.text)
                            .wrap(),
                    )
                    .child(
                        text(caption)
                            .key("settings-updates-status")
                            .font(font::CAPTION)
                            .color(if is_error { p.danger } else { p.text_muted })
                            .wrap(),
                    ),
            )
            .child(controls),
    );

    if !is_source {
        let daily_on = has_key && s.config.update_checks_daily;
        let daily_row = if has_key {
            switch_row(
                "settings-update-daily-btn",
                "Check daily while running",
                "Checks GitHub Releases in the background every 24 hours; never installs without asking",
                daily_on,
                p,
                |s| {
                    s.config.update_checks_daily = !s.config.update_checks_daily;
                    s.save_config();
                },
            )
        } else {
            // Disabled switch when no verification key exists (even if config.json has true).
            row()
                .w_full()
                .px(14.0)
                .py(11.0)
                .gap(12.0)
                .center_y()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(
                            text("Check daily while running")
                                .font(font::BODY_STRONG)
                                .color(p.text_faint),
                        )
                        .child(
                            text("Disabled because this build has no update key")
                                .font(font::CAPTION)
                                .color(p.text_faint),
                        ),
                )
                .child(
                    row()
                        .key("settings-update-daily-btn")
                        .role("switch")
                        .label("Check daily while running (disabled)")
                        .checked(false)
                        .w(36.0)
                        .h(20.0)
                        .px(2.0)
                        .center_y()
                        .justify_start()
                        .radius(10.0)
                        .fill(p.switch_off)
                        .child(el().size(16.0, 16.0).radius(8.0).fill(p.text_faint)),
                )
        };
        card = card.child(
            col()
                .w_full()
                .radius(RADIUS_LG)
                .border(1.0, p.border_subtle)
                .child(daily_row),
        );
    }

    if !s.update.persisted.extensions_seen.is_empty() {
        let mut lines = Vec::new();
        for (browser, ver) in &s.update.persisted.extensions_seen {
            let ver_label = match ver {
                Some(v) => format!("v{v}"),
                None => "version unknown".to_owned(),
            };
            lines.push(format!("{browser}: {ver_label}"));
        }
        card = card.child(
            text(format!("Seen browser extensions: {}", lines.join(" · ")))
                .key("settings-updates-extensions")
                .font(font::CAPTION)
                .color(p.text_muted)
                .wrap(),
        );
    }

    setting_block(
        "Updates",
        "Signed release verification with passGUI's pinned Ed25519 key",
        card,
        p,
    )
}

/// Update dialog: shows both versions, download size, progress, Later, and per-package actions.
fn update_modal(s: &AppState, p: Palette) -> El {
    use crate::update::fetch::RELEASES_PAGE_URL;
    use crate::update::helpers::{apt_install_command, extension_reload_steps};
    use crate::update::package::Package;
    use crate::update::worker::{InstallPhase, UpdateStatus};

    let avail = s.update.status.available().cloned();
    let title = match &avail {
        Some(u) => format!("Update to passGUI {}", u.manifest.version),
        None => "Software updates".to_owned(),
    };
    let subtitle = format!(
        "Installed: {} ({})",
        s.update.installed,
        s.update.package.label()
    );

    let mut body = col().w_full().gap(12.0);
    let mut footer_btns: Vec<El> = Vec::new();

    if let Some(u) = &avail {
        let size_text = match &u.artifact {
            Some(art) => format!("{} ({})", art.file, format_bytes(art.size)),
            None if s.update.package == Package::Source => {
                format!(
                    "Commit {}",
                    &u.manifest.commit[..12.min(u.manifest.commit.len())]
                )
            }
            None => "No package for this platform in this release".to_owned(),
        };
        body = body.child(
            row()
                .key("update-version-summary")
                .w_full()
                .padding(12.0)
                .gap(12.0)
                .center_y()
                .radius(RADIUS_LG)
                .fill(p.input_bg)
                .border(1.0, p.border_subtle)
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(3.0)
                        .child(
                            text(format!(
                                "Version {} → {}",
                                s.update.installed, u.manifest.version
                            ))
                            .font(font::BODY_STRONG)
                            .color(p.text),
                        )
                        .child(
                            text(size_text)
                                .font(font::CAPTION)
                                .color(p.text_muted)
                                .wrap(),
                        ),
                ),
        );

        // Progress bar during download
        if let UpdateStatus::Downloading {
            downloaded, total, ..
        } = &s.update.status
        {
            let pct = if *total > 0 {
                ((*downloaded as f64 / *total as f64) * 100.0).min(100.0)
            } else {
                0.0
            };
            body = body.child(
                col()
                    .key("update-download-progress")
                    .w_full()
                    .gap(6.0)
                    .child(
                        text(format!(
                            "Downloading… {} / {} ({pct:.0}%)",
                            format_bytes(*downloaded),
                            format_bytes(*total)
                        ))
                        .font(font::CAPTION_STRONG)
                        .color(p.text_secondary),
                    ),
            );
        }

        // Package-specific body & action
        match s.update.package {
            Package::AppImage => {
                if let Some(why) = &s.update.appimage_reason {
                    body = body
                        .child(text(why.clone()).font(font::BODY).color(p.warning).wrap())
                        .child(
                            text(format!("Releases page: {RELEASES_PAGE_URL}"))
                                .font(font::MONO_SMALL)
                                .color(p.text_muted)
                                .wrap(),
                        );
                } else {
                    body = body.child(
                        text(
                            "Installing locks the vault, clears the secret clipboard, replaces \
                             this AppImage atomically, and closes passGUI. Relaunch passGUI \
                             afterwards to run the new version.",
                        )
                        .font(font::CAPTION)
                        .color(p.text_secondary)
                        .wrap(),
                    );
                }
            }
            Package::Deb => {
                if let UpdateStatus::Ready { staged_path, .. } = &s.update.status {
                    let cmd = apt_install_command(staged_path);
                    let cmd_copy = cmd.clone();
                    body = body
                        .child(
                            text("Verified .deb saved privately. Install it with apt:")
                                .font(font::CAPTION)
                                .color(p.text_secondary)
                                .wrap(),
                        )
                        .child(
                            row()
                                .key("update-deb-command")
                                .w_full()
                                .padding(10.0)
                                .gap(8.0)
                                .center_y()
                                .radius(RADIUS)
                                .fill(p.input_bg)
                                .border(1.0, p.border_subtle)
                                .child(
                                    text(cmd)
                                        .font(font::MONO_SMALL)
                                        .color(p.text)
                                        .wrap()
                                        .grow(1.0)
                                        .min_w(0.0),
                                )
                                .child(
                                    kit::button(
                                        "update-copy-apt-btn",
                                        "Copy",
                                        Some(&glyphs::COPY),
                                        Tone::Secondary,
                                        p,
                                    )
                                    .on_press_tx(
                                        move |s: &mut AppState, tx| {
                                            tx.copy(&cmd_copy);
                                            s.set_toast("Copied apt install command", false);
                                        },
                                    ),
                                ),
                        );
                } else {
                    body = body.child(
                        text(
                            "Downloads and verifies the .deb package so you can install it with \
                             apt. passGUI never runs apt or asks for administrator privileges.",
                        )
                        .font(font::CAPTION)
                        .color(p.text_secondary)
                        .wrap(),
                    );
                }
            }
            Package::Dmg => {
                body = body.child(
                    text(
                        "Installing locks the vault, clears the secret clipboard, verifies the \
                         DMG and signature, replaces passGUI.app, and closes passGUI. macOS \
                         auto-updates are currently untested on Mac hardware.",
                    )
                    .font(font::CAPTION)
                    .color(p.text_secondary)
                    .wrap(),
                );
            }
            Package::Source => {
                let commit = u.manifest.commit.clone();
                let commit_copy = commit.clone();
                body = body
                    .child(
                        text(
                            "Source builds do not self-update. Check out and rebuild this signed \
                             commit manually:",
                        )
                        .font(font::CAPTION)
                        .color(p.text_secondary)
                        .wrap(),
                    )
                    .child(
                        row()
                            .key("update-source-commit")
                            .w_full()
                            .padding(10.0)
                            .gap(8.0)
                            .center_y()
                            .radius(RADIUS)
                            .fill(p.input_bg)
                            .border(1.0, p.border_subtle)
                            .child(
                                text(commit)
                                    .font(font::MONO_SMALL)
                                    .color(p.text)
                                    .wrap()
                                    .grow(1.0)
                                    .min_w(0.0),
                            )
                            .child(
                                kit::button(
                                    "update-copy-commit-btn",
                                    "Copy",
                                    Some(&glyphs::COPY),
                                    Tone::Secondary,
                                    p,
                                )
                                .on_press_tx(
                                    move |s: &mut AppState, tx| {
                                        tx.copy(&commit_copy);
                                        s.set_toast("Copied release commit hash", false);
                                    },
                                ),
                            ),
                    );
            }
        }

        // Extension updates section (if any)
        if !u.extensions.is_empty() {
            let mut ext_col = col()
                .w_full()
                .gap(6.0)
                .child(kit::overline("Browser extensions", p));
            for ext in &u.extensions {
                let browser = ext.browser;
                let cur_label = match ext.installed {
                    Some(v) => format!("v{v}"),
                    None => "version unknown".to_owned(),
                };
                let mut ext_box = col()
                    .w_full()
                    .padding(10.0)
                    .gap(6.0)
                    .radius(RADIUS)
                    .fill(p.input_bg)
                    .border(1.0, p.border_subtle)
                    .child(
                        row()
                            .w_full()
                            .gap(8.0)
                            .center_y()
                            .child(
                                col()
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .gap(2.0)
                                    .child(
                                        text(format!(
                                            "{} extension ({cur_label} → v{})",
                                            browser.as_str(),
                                            u.manifest.version
                                        ))
                                        .font(font::BODY_STRONG)
                                        .color(p.text)
                                        .wrap(),
                                    )
                                    .child(
                                        text(format!(
                                            "{} ({})",
                                            ext.artifact.file,
                                            format_bytes(ext.artifact.size)
                                        ))
                                        .font(font::CAPTION)
                                        .color(p.text_muted)
                                        .wrap(),
                                    ),
                            )
                            .child(
                                kit::button(
                                    format!("update-ext-dl-{}", browser.as_str()),
                                    if ext.saved_path.is_some() {
                                        "Re-download"
                                    } else {
                                        "Download ZIP"
                                    },
                                    Some(&glyphs::PULL),
                                    Tone::Secondary,
                                    p,
                                )
                                .on_press(
                                    move |s: &mut AppState| {
                                        s.download_extension_update(browser);
                                    },
                                ),
                            ),
                    );
                if let Some(saved) = &ext.saved_path {
                    ext_box = ext_box
                        .child(
                            text(format!("Saved: {}", saved.display()))
                                .font(font::MONO_SMALL)
                                .color(p.text)
                                .wrap(),
                        )
                        .child(
                            text(extension_reload_steps(browser))
                                .font(font::CAPTION)
                                .color(p.text_muted)
                                .wrap(),
                        );
                }
                ext_col = ext_col.child(ext_box);
            }
            body = body.child(ext_col);
        }
    }

    // Error callout
    if let UpdateStatus::Failed { reason, .. } = &s.update.status {
        body = body.child(
            row()
                .key("update-error-callout")
                .w_full()
                .padding(12.0)
                .gap(10.0)
                .center_y()
                .radius(RADIUS_LG)
                .fill(p.danger_soft)
                .border(1.0, p.danger.alpha(0.35))
                .child(icon(&glyphs::ALERT, 16.0).color(p.danger))
                .child(
                    text(reason.clone())
                        .font(font::CAPTION)
                        .color(p.text)
                        .wrap()
                        .grow(1.0)
                        .min_w(0.0),
                ),
        );
    }

    if let UpdateStatus::Installing { phase, .. } = &s.update.status {
        let msg = match phase {
            InstallPhase::WaitingForIdle => "Waiting for active vault operations to finish…",
            InstallPhase::LockingVault => "Locking vault and clearing clipboard…",
            InstallPhase::Swapping => "Replacing AppImage and closing passGUI…",
        };
        body = body.child(
            text(msg)
                .key("update-installing-status")
                .font(font::BODY_STRONG)
                .color(p.accent_fg)
                .wrap(),
        );
    }

    // Footer buttons
    if !s.update.is_locked_for_install() {
        footer_btns.push(
            kit::button("update-later-btn", "Later", None, Tone::Ghost, p).on_press(
                |s: &mut AppState| {
                    s.cancel_update_before_lock();
                    s.update.defer_later(s.config_dir.as_deref());
                    s.modal = None;
                },
            ),
        );
    }

    match &s.update.status {
        UpdateStatus::Failed { .. } => {
            footer_btns.push(
                kit::button(
                    "update-retry-btn",
                    "Retry",
                    Some(&glyphs::REFRESH),
                    Tone::Primary,
                    p,
                )
                .on_press(|s: &mut AppState| s.check_for_updates()),
            );
        }
        UpdateStatus::Available(u) | UpdateStatus::Ready { update: u, .. } => {
            match s.update.package {
                Package::AppImage
                    if s.update.launched_appimage.is_some()
                        && s.update.appimage_reason.is_none()
                        && u.artifact.is_some() =>
                {
                    footer_btns.push(
                        kit::button(
                            "update-install-btn",
                            "Install and quit",
                            Some(&glyphs::PULL),
                            Tone::Primary,
                            p,
                        )
                        .on_press_tx(|s: &mut AppState, tx| s.install_appimage_update(Some(tx))),
                    );
                }
                Package::Deb
                    if matches!(s.update.status, UpdateStatus::Available(_))
                        && u.artifact.is_some() =>
                {
                    footer_btns.push(
                        kit::button(
                            "update-download-deb-btn",
                            "Download .deb",
                            Some(&glyphs::PULL),
                            Tone::Primary,
                            p,
                        )
                        .on_press(|s: &mut AppState| s.download_deb_update()),
                    );
                }
                _ => {}
            }
        }
        _ => {}
    }

    shell_closing(
        "update-modal",
        (&glyphs::PULL, p.accent_fg, p.accent_soft),
        &title,
        Some(&subtitle),
        520.0,
        None,
        body,
        footer_buttons(footer_btns),
        p,
        close_update_modal,
    )
}
