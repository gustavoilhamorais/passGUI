use crate::app_state::{
    AppState, EditorModal, GeneratorModal, GeneratorMode, KeyringModal, ModalState, RenameModal,
};
use crate::config::ThemeMode;
use crate::generator::{assess_strength, generate_password};
use crate::ui::glyphs;
use crate::ui::kit::{self, RADIUS, RADIUS_LG, RADIUS_SM, RADIUS_XL, Tone};
use crate::ui::theme::{Palette, font};
use crate::unlock::UnlockMode;
use crate::worker::WorkerRequest;
use rune::{
    Beat, Color, Cursor, Easing, El, Icon, MotionIntent, ScrollSpec, Sequence, TextEdit,
    Transition, col, el, icon, row, text, text_input,
};

/// Clear space kept around a modal card in a small window.
const MODAL_MARGIN: f32 = 24.0;

pub const KEYRING_PASSPHRASE_KEY: &str = "keyring-passphrase";

/// A rejected passphrase in the keyring dialog shakes its field.
static SHAKE: [Beat; 6] = [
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
fn shell(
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
    let mut titles = col().grow(1.0).min_w(0.0).gap(2.0).child(
        text(title.to_owned())
            .font(font::TITLE)
            .color(p.text)
            .truncate(),
    );
    if let Some(sub) = subtitle {
        titles = titles.child(
            text(sub.to_owned())
                .font(font::CAPTION)
                .color(p.text_muted)
                .truncate(),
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
            .on_press(|s: &mut AppState| s.modal = None),
    );

    col()
        .key(key)
        .role("dialog")
        .label(title.to_owned())
        // Everything outside the card is inert while it is up: presses on the backdrop (or
        // anywhere the card doesn't handle) never reach the panes behind it. Escape closes it;
        // an outside press doesn't, so a half-filled form isn't lost to a stray click.
        .modal(false, |s: &mut AppState| s.modal = None)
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

fn footer_buttons(items: Vec<El>) -> El {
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
            let _ = s.config.save();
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
            let _ = s.config.save();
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
            let _ = s.config.save();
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
            kit::button("settings-switch-vault-btn", "Switch…", None, Tone::Secondary, p)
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
                        let _ = s.config.save();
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
                        let _ = s.config.save();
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
                        let _ = s.config.save();
                    },
                )),
        );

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
