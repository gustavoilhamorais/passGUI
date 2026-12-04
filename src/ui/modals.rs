use crate::app_state::{
    AppState, EditorModal, GeneratorModal, GeneratorMode, ModalState, RenameModal,
};
use crate::generator::{StrengthLevel, assess_strength, generate_password};
use crate::ui::theme::Palette;
use crate::worker::WorkerRequest;
use rune::tok::{radius, space, type_};
use rune::{El, TextEdit, col, el, row, text, text_input};

pub fn modal_overlay(s: &AppState, p: Palette) -> Option<El> {
    let modal = s.modal.as_ref()?;
    let card = match modal {
        ModalState::Editor(ed) => editor_modal(ed, p),
        ModalState::Generator(gm) => generator_modal(gm, p),
        ModalState::ConfirmDelete { path } => confirm_delete_modal(path, p),
        ModalState::Rename(ren) => rename_modal(ren, p),
        ModalState::Settings => settings_modal(s, p),
    };

    Some(
        el().key("modal-backdrop")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .center()
            .fill(p.modal_backdrop)
            .on_escape(|s: &mut AppState, _tx| s.modal = None)
            .child(card),
    )
}

fn editor_modal(ed: &EditorModal, p: Palette) -> El {
    let title = if ed.is_new {
        "New Vault Entry"
    } else {
        "Edit Vault Entry"
    };

    let mut form = col().w_full().gap(space::S2);

    form = form.child(labeled_input(
        "Path (e.g. work/example-service)",
        "editor-path",
        &ed.path,
        p,
        |s: &mut AppState| match s.modal.as_mut() {
            Some(ModalState::Editor(e)) => &mut e.path,
            _ => &mut s.search,
        },
    ));

    if ed.raw_mode {
        form = form.child(labeled_input(
            "Raw pass entry content",
            "editor-raw",
            &ed.raw_body,
            p,
            |s: &mut AppState| match s.modal.as_mut() {
                Some(ModalState::Editor(e)) => &mut e.raw_body,
                _ => &mut s.search,
            },
        ));
    } else {
        form = form
            .child(labeled_input(
                "Username / Login",
                "editor-username",
                &ed.username,
                p,
                |s: &mut AppState| match s.modal.as_mut() {
                    Some(ModalState::Editor(e)) => &mut e.username,
                    _ => &mut s.search,
                },
            ))
            .child(
                col()
                    .w_full()
                    .gap(4.0)
                    .child(
                        row()
                            .w_full()
                            .justify_between()
                            .center_y()
                            .child(text("Password").font(type_::SECTION).color(p.text_muted))
                            .child(
                                row()
                                    .key("editor-gen-pw-btn")
                                    .role("button")
                                    .label("Generate Password")
                                    .h(22.0)
                                    .px(space::S2)
                                    .center()
                                    .radius(radius::SM)
                                    .fill(p.accent_soft)
                                    .hover(p.card_selected)
                                    .on_press(|s: &mut AppState| {
                                        let pw = generate_password(&s.config.password_defaults);
                                        if let Some(ModalState::Editor(e)) = s.modal.as_mut() {
                                            e.password = TextEdit::new(pw.as_str());
                                        }
                                    })
                                    .child(text("Generate").font(type_::SECTION).color(p.accent)),
                            ),
                    )
                    .child(input_box("editor-password", "Password", &ed.password, p, |s| {
                        match s.modal.as_mut() {
                            Some(ModalState::Editor(e)) => &mut e.password,
                            _ => &mut s.search,
                        }
                    })),
            )
            .child(labeled_input(
                "Website URL",
                "editor-url",
                &ed.url,
                p,
                |s: &mut AppState| match s.modal.as_mut() {
                    Some(ModalState::Editor(e)) => &mut e.url,
                    _ => &mut s.search,
                },
            ))
            .child(labeled_input(
                "TOTP (otpauth://... or Base32 secret)",
                "editor-totp",
                &ed.totp,
                p,
                |s: &mut AppState| match s.modal.as_mut() {
                    Some(ModalState::Editor(e)) => &mut e.totp,
                    _ => &mut s.search,
                },
            ))
            .child(labeled_input(
                "Notes",
                "editor-notes",
                &ed.notes,
                p,
                |s: &mut AppState| match s.modal.as_mut() {
                    Some(ModalState::Editor(e)) => &mut e.notes,
                    _ => &mut s.search,
                },
            ));
    }

    col()
        .key("editor-modal")
        .w(520.0)
        .px(20.0).py(20.0)
        .gap(space::S3)
        .radius(radius::LG)
        .fill(p.modal_bg)
        .border(1.0, p.border)
        .child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .child(text(title).font(type_::TITLE).color(p.text))
                .child(
                    row()
                        .key("editor-mode-toggle")
                        .role("button")
                        .label("Toggle Raw Mode")
                        .h(26.0)
                        .px(space::S2)
                        .center()
                        .radius(radius::SM)
                        .fill(p.card)
                        .hover(p.card_hover)
                        .border(1.0, p.border_subtle)
                        .on_press(|s: &mut AppState| {
                            if let Some(ModalState::Editor(e)) = s.modal.as_mut() {
                                if !e.raw_mode {
                                    let content = e.build_content();
                                    e.raw_body = TextEdit::new(content.as_str());
                                }
                                e.raw_mode = !e.raw_mode;
                            }
                        })
                        .child(
                            text(if ed.raw_mode { "Structured" } else { "Raw Mode" })
                                .font(type_::SECTION)
                                .color(p.text_secondary),
                        ),
                ),
        )
        .child(form)
        .child(
            row()
                .w_full()
                .justify_end()
                .gap(space::S2)
                .child(secondary_btn("editor-cancel-btn", "Cancel", p, |s| {
                    s.modal = None;
                }))
                .child(primary_btn("editor-save-btn", "Save Entry", p, |s| {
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
                })),
        )
}

fn generator_modal(gm: &GeneratorModal, p: Palette) -> El {
    let health = assess_strength(&gm.preview);
    let strength_color = match health.level {
        StrengthLevel::Weak => p.danger,
        StrengthLevel::Fair => p.warning,
        StrengthLevel::Strong | StrengthLevel::Excellent => p.success,
    };

    let mode_tabs = row()
        .w_full()
        .gap(space::S2)
        .child(tab_btn(
            "gen-mode-pw",
            "Password",
            gm.mode == GeneratorMode::Password,
            p,
            |s| {
                if let Some(ModalState::Generator(g)) = s.modal.as_mut() {
                    g.mode = GeneratorMode::Password;
                    g.regenerate();
                }
            },
        ))
        .child(tab_btn(
            "gen-mode-phrase",
            "Passphrase",
            gm.mode == GeneratorMode::Passphrase,
            p,
            |s| {
                if let Some(ModalState::Generator(g)) = s.modal.as_mut() {
                    g.mode = GeneratorMode::Passphrase;
                    g.regenerate();
                }
            },
        ));

    let options_block = match gm.mode {
        GeneratorMode::Password => col()
            .w_full()
            .gap(space::S2)
            .child(stepper_row(
                "Length",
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
                    .gap(space::S2)
                    .child(toggle_chip("gen-upper", "A-Z", gm.pw_opts.uppercase, p, |s| {
                        if let Some(ModalState::Generator(g)) = s.modal.as_mut() {
                            g.pw_opts.uppercase = !g.pw_opts.uppercase;
                            g.regenerate();
                        }
                    }))
                    .child(toggle_chip("gen-lower", "a-z", gm.pw_opts.lowercase, p, |s| {
                        if let Some(ModalState::Generator(g)) = s.modal.as_mut() {
                            g.pw_opts.lowercase = !g.pw_opts.lowercase;
                            g.regenerate();
                        }
                    }))
                    .child(toggle_chip("gen-digits", "0-9", gm.pw_opts.digits, p, |s| {
                        if let Some(ModalState::Generator(g)) = s.modal.as_mut() {
                            g.pw_opts.digits = !g.pw_opts.digits;
                            g.regenerate();
                        }
                    }))
                    .child(toggle_chip("gen-symbols", "!@#", gm.pw_opts.symbols, p, |s| {
                        if let Some(ModalState::Generator(g)) = s.modal.as_mut() {
                            g.pw_opts.symbols = !g.pw_opts.symbols;
                            g.regenerate();
                        }
                    })),
            ),
        GeneratorMode::Passphrase => col()
            .w_full()
            .gap(space::S2)
            .child(stepper_row(
                "Words",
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
                    .gap(space::S2)
                    .child(toggle_chip(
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
                    .child(toggle_chip(
                        "gen-num",
                        "Include Number",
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

    col()
        .key("generator-modal")
        .w(480.0)
        .px(20.0).py(20.0)
        .gap(space::S3)
        .radius(radius::LG)
        .fill(p.modal_bg)
        .border(1.0, p.border)
        .child(text("Password Generator").font(type_::TITLE).color(p.text))
        .child(mode_tabs)
        .child(
            col()
                .w_full()
                .px(space::S3).py(space::S3)
                .gap(space::S2)
                .radius(radius::MD)
                .fill(p.input_bg)
                .border(1.0, p.border)
                .child(
                    text(gm.preview.as_str())
                        .key("gen-preview-text")
                        .font(type_::TITLE)
                        .color(p.text),
                )
                .child(
                    text(format!(
                        "{} ({:.0} bits entropy)",
                        health.level.label(),
                        health.entropy_bits
                    ))
                    .font(type_::SECTION)
                    .color(strength_color),
                ),
        )
        .child(options_block)
        .child(
            row()
                .w_full()
                .justify_between()
                .child(secondary_btn("gen-regen-btn", "Regenerate", p, |s| {
                    if let Some(ModalState::Generator(g)) = s.modal.as_mut() {
                        g.regenerate();
                    }
                }))
                .child(
                    row()
                        .gap(space::S2)
                        .child(secondary_btn("gen-close-btn", "Close", p, |s| {
                            s.modal = None;
                        }))
                        .child(
                            row()
                                .key("gen-copy-btn")
                                .role("button")
                                .label("Copy Generated Password")
                                .h(32.0)
                                .px(16.0)
                                .center()
                                .radius(radius::MD)
                                .fill(p.accent)
                                .hover(p.accent_hover)
                                .on_press_tx(move |s: &mut AppState, tx| {
                                    s.copy_secret_text(tx, &preview_copy, "Generated secret copied");
                                })
                                .child(text("Copy Secret").font(type_::LABEL).color(p.accent_text)),
                        ),
                ),
        )
}

fn confirm_delete_modal(path: &str, p: Palette) -> El {
    let del_path = path.to_owned();
    col()
        .key("confirm-delete-modal")
        .w(420.0)
        .px(20.0).py(20.0)
        .gap(space::S3)
        .radius(radius::LG)
        .fill(p.modal_bg)
        .border(1.0, p.danger)
        .child(text("Delete Entry?").font(type_::TITLE).color(p.danger))
        .child(
            text(format!(
                "Permanently delete '{path}' from your pass store? This cannot be undone unless backed by git."
            ))
            .font(type_::BODY)
            .color(p.text_secondary),
        )
        .child(
            row()
                .w_full()
                .justify_end()
                .gap(space::S2)
                .child(secondary_btn("delete-cancel-btn", "Cancel", p, |s| {
                    s.modal = None;
                }))
                .child(
                    row()
                        .key("delete-confirm-btn")
                        .role("button")
                        .label("Confirm Delete")
                        .h(32.0)
                        .px(16.0)
                        .center()
                        .radius(radius::MD)
                        .fill(p.danger)
                        .on_press(move |s: &mut AppState| {
                            s.request(WorkerRequest::DeleteEntry {
                                path: del_path.clone(),
                            });
                        })
                        .child(text("Delete").font(type_::LABEL).color(p.accent_text)),
                ),
        )
}

fn rename_modal(ren: &RenameModal, p: Palette) -> El {
    let title = if ren.duplicate {
        "Duplicate Entry"
    } else {
        "Move / Rename Entry"
    };
    col()
        .key("rename-modal")
        .w(440.0)
        .px(20.0).py(20.0)
        .gap(space::S3)
        .radius(radius::LG)
        .fill(p.modal_bg)
        .border(1.0, p.border)
        .child(text(title).font(type_::TITLE).color(p.text))
        .child(
            text(format!("Source: {}", ren.old_path))
                .font(type_::SECTION)
                .color(p.text_muted),
        )
        .child(labeled_input(
            "Destination path",
            "rename-path-input",
            &ren.new_path,
            p,
            |s: &mut AppState| match s.modal.as_mut() {
                Some(ModalState::Rename(r)) => &mut r.new_path,
                _ => &mut s.search,
            },
        ))
        .child(
            row()
                .w_full()
                .justify_end()
                .gap(space::S2)
                .child(secondary_btn("rename-cancel-btn", "Cancel", p, |s| {
                    s.modal = None;
                }))
                .child(primary_btn("rename-confirm-btn", "Confirm", p, |s| {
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
                })),
        )
}

fn settings_modal(s: &AppState, p: Palette) -> El {
    let clip_label = if s.config.clipboard_clear_secs == 0 {
        "Off".into()
    } else {
        format!("{}s", s.config.clipboard_clear_secs)
    };
    let lock_label = if s.config.auto_lock_secs == 0 {
        "Off".into()
    } else {
        format!("{}m", s.config.auto_lock_secs / 60)
    };

    col()
        .key("settings-modal")
        .w(480.0)
        .px(20.0).py(20.0)
        .gap(space::S3)
        .radius(radius::LG)
        .fill(p.modal_bg)
        .border(1.0, p.border)
        .child(text("Settings").font(type_::TITLE).color(p.text))
        .child(
            col()
                .w_full()
                .px(space::S3).py(space::S3)
                .gap(4.0)
                .radius(radius::MD)
                .fill(p.card)
                .border(1.0, p.border_subtle)
                .child(text("VAULT").font(type_::SECTION).color(p.text_muted))
                .child(
                    text(format!("{} ({} entries)", s.store_dir_display, s.entries.len()))
                        .font(type_::BODY)
                        .color(p.text),
                ),
        )
        .child(setting_row(
            "Theme",
            "settings-theme-btn",
            s.config.theme.label(),
            p,
            |s| {
                s.config.theme = s.config.theme.next();
                let _ = s.config.save();
            },
        ))
        .child(setting_row(
            "Clipboard auto-clear",
            "settings-clip-btn",
            &clip_label,
            p,
            |s| {
                s.config.clipboard_clear_secs = match s.config.clipboard_clear_secs {
                    15 => 30,
                    30 => 45,
                    45 => 60,
                    60 => 0,
                    _ => 15,
                };
                let _ = s.config.save();
            },
        ))
        .child(setting_row(
            "Auto-lock idle timeout",
            "settings-lock-btn",
            &lock_label,
            p,
            |s| {
                s.config.auto_lock_secs = match s.config.auto_lock_secs {
                    60 => 300,
                    300 => 900,
                    900 => 0,
                    _ => 60,
                };
                let _ = s.config.save();
            },
        ))
        .child(setting_row(
            "Close window to topbar tray",
            "settings-tray-btn",
            if s.config.close_to_tray { "On" } else { "Off" },
            p,
            |s| {
                s.config.close_to_tray = !s.config.close_to_tray;
                let _ = s.config.save();
            },
        ))
        .child(setting_row(
            "Lock vault on window close",
            "settings-lock-close-btn",
            if s.config.lock_on_close { "On" } else { "Off" },
            p,
            |s| {
                s.config.lock_on_close = !s.config.lock_on_close;
                let _ = s.config.save();
            },
        ))
        .child(
            row()
                .w_full()
                .justify_end()
                .child(primary_btn("settings-close-btn", "Done", p, |s| {
                    s.modal = None;
                })),
        )
}

fn labeled_input(
    label: &str,
    key: &'static str,
    edit: &TextEdit,
    p: Palette,
    accessor: fn(&mut AppState) -> &mut TextEdit,
) -> El {
    col()
        .w_full()
        .gap(4.0)
        .child(text(label.to_owned()).font(type_::SECTION).color(p.text_muted))
        .child(input_box(key, label, edit, p, accessor))
}

fn input_box(
    key: &'static str,
    label: &str,
    edit: &TextEdit,
    p: Palette,
    accessor: fn(&mut AppState) -> &mut TextEdit,
) -> El {
    el().w_full()
        .h(34.0)
        .px(space::S2)
        .center_y()
        .radius(radius::MD)
        .fill(p.input_bg)
        .border(1.0, p.border)
        .child(
            text_input(edit, type_::BODY)
                .key(key)
                .label(label.to_owned())
                .color(p.text)
                .on_edit(accessor),
        )
}

fn setting_row(
    label: &str,
    btn_key: &'static str,
    value: &str,
    p: Palette,
    f: impl Fn(&mut AppState) + 'static,
) -> El {
    row()
        .w_full()
        .justify_between()
        .center_y()
        .child(text(label.to_owned()).font(type_::BODY).color(p.text))
        .child(
            row()
                .key(btn_key)
                .role("button")
                .label(label.to_owned())
                .h(28.0)
                .px(space::S3)
                .center()
                .radius(radius::MD)
                .fill(p.card)
                .hover(p.card_hover)
                .border(1.0, p.border_subtle)
                .on_press(f)
                .child(text(value.to_owned()).font(type_::LABEL).color(p.accent)),
        )
}

fn stepper_row(
    label: &str,
    val: usize,
    dec_key: &'static str,
    inc_key: &'static str,
    p: Palette,
    on_dec: impl Fn(&mut AppState) + 'static,
    on_inc: impl Fn(&mut AppState) + 'static,
) -> El {
    row()
        .w_full()
        .justify_between()
        .center_y()
        .child(text(format!("{label}: {val}")).font(type_::BODY).color(p.text))
        .child(
            row()
                .gap(space::S2)
                .child(secondary_btn(dec_key, "-", p, on_dec))
                .child(secondary_btn(inc_key, "+", p, on_inc)),
        )
}

fn tab_btn(
    key: &'static str,
    label: &'static str,
    active: bool,
    p: Palette,
    f: impl Fn(&mut AppState) + 'static,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .grow(1.0)
        .h(30.0)
        .center()
        .radius(radius::MD)
        .fill(if active { p.accent } else { p.card })
        .hover(if active { p.accent_hover } else { p.card_hover })
        .border(1.0, if active { p.accent } else { p.border_subtle })
        .on_press(f)
        .child(
            text(label)
                .font(type_::LABEL)
                .color(if active { p.accent_text } else { p.text_secondary }),
        )
}

fn toggle_chip(
    key: &'static str,
    label: &'static str,
    active: bool,
    p: Palette,
    f: impl Fn(&mut AppState) + 'static,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .grow(1.0)
        .h(28.0)
        .center()
        .radius(radius::MD)
        .fill(if active { p.accent_soft } else { p.card })
        .border(1.0, if active { p.accent } else { p.border_subtle })
        .on_press(f)
        .child(
            text(label)
                .font(type_::SECTION)
                .color(if active { p.accent } else { p.text_muted }),
        )
}

fn primary_btn(
    key: &'static str,
    label: &'static str,
    p: Palette,
    f: impl Fn(&mut AppState) + 'static,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .h(32.0)
        .px(16.0)
        .center()
        .radius(radius::MD)
        .fill(p.accent)
        .hover(p.accent_hover)
        .on_press(f)
        .child(text(label).font(type_::LABEL).color(p.accent_text))
}

fn secondary_btn(
    key: &'static str,
    label: &'static str,
    p: Palette,
    f: impl Fn(&mut AppState) + 'static,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .h(32.0)
        .px(space::S3)
        .center()
        .radius(radius::MD)
        .fill(p.card)
        .hover(p.card_hover)
        .border(1.0, p.border_subtle)
        .on_press(f)
        .child(text(label).font(type_::LABEL).color(p.text_secondary))
}
