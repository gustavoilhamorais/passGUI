use crate::app_state::{AppState, EditorModal, ModalState, RenameModal};
use crate::generator::{StrengthLevel, assess_strength};
use crate::pass_format::ParsedEntry;
use crate::totp::TotpConfig;
use crate::ui::icons::app_icon_pixels;
use crate::ui::theme::Palette;
use rune::tok::{radius, space, type_};
use rune::{El, ScrollSpec, TextEdit, col, el, row, text};

pub fn detail_pane(s: &AppState, p: Palette) -> El {
    let Some(path) = &s.selected_path else {
        return empty_hero(s, p);
    };

    if s.decrypting {
        return col()
            .key("detail-decrypting")
            .grow(1.0)
            .h_full()
            .center()
            .gap(space::S2)
            .fill(p.bg)
            .child(text(format!("Decrypting {path}...")).font(type_::TITLE).color(p.text))
            .child(
                text("Waiting for pass / gpg-agent")
                    .font(type_::BODY)
                    .color(p.text_muted),
            );
    }

    let Some(entry) = &s.active_entry else {
        return col()
            .key("detail-locked")
            .grow(1.0)
            .h_full()
            .center()
            .gap(space::S3)
            .fill(p.bg)
            .child(text(path).font(type_::TITLE).color(p.text))
            .child(
                text("Entry is locked. Click below to decrypt with GPG.")
                    .font(type_::BODY)
                    .color(p.text_muted),
            )
            .child({
                let p_clone = path.clone();
                row()
                    .key("unlock-entry-btn")
                    .role("button")
                    .label("Decrypt Entry")
                    .h(34.0)
                    .px(16.0)
                    .center()
                    .radius(radius::MD)
                    .fill(p.accent)
                    .hover(p.accent_hover)
                    .on_press(move |s: &mut AppState| s.select_entry(p_clone.clone()))
                    .child(text("Decrypt").font(type_::LABEL).color(p.accent_text))
            });
    };

    render_entry_detail(path, entry, s, p)
}

fn empty_hero(s: &AppState, p: Palette) -> El {
    col()
        .key("detail-empty")
        .grow(1.0)
        .h_full()
        .center()
        .gap(space::S3)
        .fill(p.bg)
        .child(el().size(64.0, 64.0).pixels(app_icon_pixels()))
        .child(text("passGUI").font(type_::TITLE).color(p.text))
        .child(
            text(format!(
                "Select an entry from {} items, or press Ctrl+N to create one.",
                s.entries.len()
            ))
            .font(type_::BODY)
            .color(p.text_secondary),
        )
        .child(
            text("Ctrl+K Search  |  Ctrl+G Generator  |  Ctrl+L Lock")
                .font(type_::SECTION)
                .color(p.text_muted),
        )
}

fn render_entry_detail(path: &str, entry: &ParsedEntry, s: &AppState, p: Palette) -> El {
    let (folder, title) = match path.rsplit_once('/') {
        Some((f, n)) => (f, n),
        None => ("root", path),
    };

    let path_for_edit = path.to_owned();
    let entry_for_edit = entry.clone();
    let path_for_rename = path.to_owned();
    let path_for_dup = path.to_owned();
    let path_for_del = path.to_owned();

    let header = row()
        .key("detail-header")
        .w_full()
        .justify_between()
        .center_y()
        .pb(space::S3)
        .child(
            col()
                .gap(4.0)
                .child(
                    row()
                        .gap(space::S2)
                        .center_y()
                        .child(text(title).key("detail-title").font(type_::TITLE).color(p.text))
                        .child(badge(entry.kind.label(), p.accent_soft, p.accent)),
                )
                .child(text(folder).font(type_::SECTION).color(p.text_muted)),
        )
        .child(
            row()
                .gap(space::S2)
                .child(action_btn("edit-entry-btn", "Edit", p, move |s| {
                    let modal = EditorModal::from_existing(&path_for_edit, &entry_for_edit);
                    s.modal = Some(ModalState::Editor(Box::new(modal)));
                }))
                .child(action_btn("rename-entry-btn", "Move", p, move |s| {
                    s.modal = Some(ModalState::Rename(Box::new(RenameModal {
                        old_path: path_for_rename.clone(),
                        new_path: TextEdit::new(&path_for_rename),
                        duplicate: false,
                    })));
                }))
                .child(action_btn("dup-entry-btn", "Duplicate", p, move |s| {
                    s.modal = Some(ModalState::Rename(Box::new(RenameModal {
                        old_path: path_for_dup.clone(),
                        new_path: TextEdit::new(format!("{path_for_dup}-copy")),
                        duplicate: true,
                    })));
                }))
                .child(action_btn(
                    "toggle-raw-btn",
                    if s.show_raw { "Structured" } else { "Raw" },
                    p,
                    |s| s.show_raw = !s.show_raw,
                ))
                .child(
                    row()
                        .key("delete-entry-btn")
                        .role("button")
                        .label("Delete Entry")
                        .h(30.0)
                        .px(space::S3)
                        .center()
                        .radius(radius::MD)
                        .fill(p.danger_soft)
                        .hover(p.danger)
                        .on_press(move |s: &mut AppState| {
                            s.modal = Some(ModalState::ConfirmDelete {
                                path: path_for_del.clone(),
                            });
                        })
                        .child(text("Delete").font(type_::LABEL).color(p.danger)),
                ),
        );

    let mut body = col().key("detail-body").w_full().gap(space::S3).pt(space::S3);

    if s.show_raw {
        body = body.child(
            col()
                .key("raw-card")
                .w_full()
                .px(space::S3).py(space::S3)
                .gap(space::S2)
                .radius(radius::LG)
                .fill(p.card)
                .border(1.0, p.border_subtle)
                .child(text("Raw pass entry").font(type_::SECTION).color(p.text_muted))
                .child(
                    text(if s.password_revealed {
                        entry.raw.as_str().to_owned()
                    } else {
                        "Hidden — click Reveal on the secret field to view raw plaintext.".into()
                    })
                    .font(type_::BODY)
                    .color(p.text),
                ),
        );
    } else {
        // Primary secret / password card
        if !entry.secret.is_empty() {
            let health = assess_strength(&entry.secret);
            let (badge_bg, badge_fg) = match health.level {
                StrengthLevel::Weak => (p.danger_soft, p.danger),
                StrengthLevel::Fair => (p.warning_soft, p.warning),
                StrengthLevel::Strong | StrengthLevel::Excellent => (p.success_soft, p.success),
            };
            let display_secret = if s.password_revealed {
                entry.secret.as_str().to_owned()
            } else {
                "•".repeat(entry.secret.chars().count().clamp(8, 24))
            };
            let secret_for_copy = entry.secret.as_str().to_owned();
            let secret_card = col()
                .key("secret-card")
                .w_full()
                .px(space::S3).py(space::S3)
                .gap(space::S2)
                .radius(radius::LG)
                .fill(p.card)
                .border(1.0, p.border_subtle)
                .child(
                    row()
                        .w_full()
                        .justify_between()
                        .center_y()
                        .child(text("PASSWORD").font(type_::SECTION).color(p.text_muted))
                        .child(badge(
                            &format!("{} ({:.0} bits)", health.level.label(), health.entropy_bits),
                            badge_bg,
                            badge_fg,
                        )),
                )
                .child(
                    row()
                        .w_full()
                        .justify_between()
                        .center_y()
                        .gap(space::S2)
                        .child(
                            text(display_secret)
                                .key("detail-password-value")
                                .font(type_::TITLE)
                                .color(p.text),
                        )
                        .child(
                            row()
                                .gap(space::S2)
                                .child(action_btn(
                                    "reveal-password-btn",
                                    if s.password_revealed { "Hide" } else { "Reveal" },
                                    p,
                                    |s| s.password_revealed = !s.password_revealed,
                                ))
                                .child(
                                    row()
                                        .key("copy-password-btn")
                                        .role("button")
                                        .label("Copy Password")
                                        .h(30.0)
                                        .px(space::S3)
                                        .center()
                                        .radius(radius::MD)
                                        .fill(p.accent)
                                        .hover(p.accent_hover)
                                        .on_press_tx(move |s: &mut AppState, tx| {
                                            s.copy_secret_text(tx, &secret_for_copy, "Password copied");
                                        })
                                        .child(text("Copy").font(type_::LABEL).color(p.accent_text)),
                                ),
                        ),
                );
            body = body.child(secret_card);
        }

        // Username
        if let Some(username) = &entry.username {
            let u_copy = username.clone();
            body = body.child(field_card(
                "username-card",
                "USERNAME / LOGIN",
                username,
                "copy-username-btn",
                "Copy",
                p,
                move |s, tx| {
                    tx.copy(&u_copy);
                    s.set_toast("Username copied", false);
                },
            ));
        }

        // Live TOTP 2FA card
        if let Some(totp_raw) = &entry.totp {
            let totp_card = match TotpConfig::parse(totp_raw) {
                Ok(cfg) => {
                    let live = cfg.generate_now();
                    let formatted = if live.code.len() == 6 {
                        format!("{} {}", &live.code[..3], &live.code[3..])
                    } else {
                        live.code.clone()
                    };
                    let code_copy = live.code.clone();
                    col()
                        .key("totp-card")
                        .w_full()
                        .px(space::S3).py(space::S3)
                        .gap(space::S2)
                        .radius(radius::LG)
                        .fill(p.card)
                        .border(1.0, p.border_subtle)
                        .child(
                            row()
                                .w_full()
                                .justify_between()
                                .center_y()
                                .child(text("2FA / TOTP").font(type_::SECTION).color(p.text_muted))
                                .child(badge(
                                    &format!("{}s left", live.remaining_secs),
                                    p.success_soft,
                                    p.success,
                                )),
                        )
                        .child(
                            row()
                                .w_full()
                                .justify_between()
                                .center_y()
                                .child(
                                    text(formatted)
                                        .key("totp-code-value")
                                        .font(type_::TITLE)
                                        .color(p.success),
                                )
                                .child(
                                    row()
                                        .key("copy-totp-btn")
                                        .role("button")
                                        .label("Copy TOTP")
                                        .h(30.0)
                                        .px(space::S3)
                                        .center()
                                        .radius(radius::MD)
                                        .fill(p.success_soft)
                                        .hover(p.card_hover)
                                        .on_press_tx(move |s: &mut AppState, tx| {
                                            s.copy_secret_text(tx, &code_copy, "2FA code copied");
                                        })
                                        .child(text("Copy Code").font(type_::LABEL).color(p.success)),
                                ),
                        )
                }
                Err(err) => col()
                    .key("totp-card-err")
                    .w_full()
                    .px(space::S3).py(space::S3)
                    .radius(radius::LG)
                    .fill(p.card)
                    .border(1.0, p.danger)
                    .child(text(format!("Invalid TOTP: {err}")).font(type_::BODY).color(p.danger)),
            };
            body = body.child(totp_card);
        }

        // URLs
        for (i, url) in entry.urls.iter().enumerate() {
            let u_copy = url.clone();
            body = body.child(field_card(
                &format!("url-card-{i}"),
                "WEBSITE",
                url,
                &format!("copy-url-{i}"),
                "Copy URL",
                p,
                move |s, tx| {
                    tx.copy(&u_copy);
                    s.set_toast("URL copied", false);
                },
            ));
        }

        // Card details
        if let Some(card) = &entry.card {
            let mut c_col = col()
                .key("card-details")
                .w_full()
                .px(space::S3).py(space::S3)
                .gap(space::S2)
                .radius(radius::LG)
                .fill(p.card)
                .border(1.0, p.border_subtle)
                .child(text("PAYMENT CARD").font(type_::SECTION).color(p.text_muted));
            if let Some(h) = &card.cardholder_name {
                c_col = c_col.child(kv_line("Cardholder", h, p));
            }
            if let Some(b) = &card.brand {
                c_col = c_col.child(kv_line("Brand", b, p));
            }
            if card.exp_month.is_some() || card.exp_year.is_some() {
                let exp = format!(
                    "{}/{}",
                    card.exp_month.as_deref().unwrap_or("--"),
                    card.exp_year.as_deref().unwrap_or("----")
                );
                c_col = c_col.child(kv_line("Expires", &exp, p));
            }
            if let Some(code) = &card.code {
                let shown = if s.password_revealed {
                    code.as_str()
                } else {
                    "•••"
                };
                c_col = c_col.child(kv_line("Security Code", shown, p));
            }
            body = body.child(c_col);
        }

        // SSH Key details
        if let Some(ssh) = &entry.ssh {
            let mut s_col = col()
                .key("ssh-details")
                .w_full()
                .px(space::S3).py(space::S3)
                .gap(space::S2)
                .radius(radius::LG)
                .fill(p.card)
                .border(1.0, p.border_subtle)
                .child(text("SSH KEY").font(type_::SECTION).color(p.text_muted));
            if let Some(fp) = &ssh.fingerprint {
                s_col = s_col.child(kv_line("Fingerprint", fp, p));
            }
            if let Some(pk) = &ssh.public_key {
                s_col = s_col.child(kv_line("Public Key", pk, p));
            }
            body = body.child(s_col);
        }

        // Identity / Custom fields
        if !entry.identity.is_empty() || !entry.custom_fields.is_empty() {
            let mut f_col = col()
                .key("custom-fields-card")
                .w_full()
                .px(space::S3).py(space::S3)
                .gap(space::S2)
                .radius(radius::LG)
                .fill(p.card)
                .border(1.0, p.border_subtle)
                .child(text("FIELDS").font(type_::SECTION).color(p.text_muted));
            for (k, v) in entry.identity.iter().chain(entry.custom_fields.iter()) {
                f_col = f_col.child(kv_line(k, v, p));
            }
            body = body.child(f_col);
        }

        // Notes
        if !entry.notes.trim().is_empty() {
            body = body.child(
                col()
                    .key("notes-card")
                    .w_full()
                    .px(space::S3).py(space::S3)
                    .gap(space::S2)
                    .radius(radius::LG)
                    .fill(p.card)
                    .border(1.0, p.border_subtle)
                    .child(text("NOTES").font(type_::SECTION).color(p.text_muted))
                    .child(text(&entry.notes).font(type_::BODY).color(p.text)),
            );
        }
    }

    col()
        .key("detail-pane")
        .grow(1.0)
        .h_full()
        .px(20.0).py(20.0)
        .fill(p.bg)
        .child(header)
        .child(
            col()
                .key("detail-scroll")
                .w_full()
                .grow(1.0)
                .scroll(ScrollSpec::default())
                .child(body),
        )
}

fn field_card(
    key: &str,
    label: &str,
    value: &str,
    btn_key: &str,
    btn_label: &str,
    p: Palette,
    on_copy: impl Fn(&mut AppState, &mut rune::Tx) + 'static,
) -> El {
    col()
        .key(key.to_owned())
        .w_full()
        .px(space::S3).py(space::S3)
        .gap(space::S1)
        .radius(radius::LG)
        .fill(p.card)
        .border(1.0, p.border_subtle)
        .child(text(label.to_owned()).font(type_::SECTION).color(p.text_muted))
        .child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .gap(space::S2)
                .child(text(value.to_owned()).font(type_::BODY).color(p.text))
                .child(
                    row()
                        .key(btn_key.to_owned())
                        .role("button")
                        .label(btn_label.to_owned())
                        .h(28.0)
                        .px(space::S3)
                        .center()
                        .radius(radius::MD)
                        .fill(p.input_bg)
                        .hover(p.card_hover)
                        .border(1.0, p.border_subtle)
                        .on_press_tx(on_copy)
                        .child(text(btn_label.to_owned()).font(type_::SECTION).color(p.text_secondary)),
                ),
        )
}

fn kv_line(k: &str, v: &str, p: Palette) -> El {
    row()
        .w_full()
        .justify_between()
        .gap(space::S3)
        .child(text(k.to_owned()).font(type_::SECTION).color(p.text_muted))
        .child(text(v.to_owned()).font(type_::BODY).color(p.text))
}

fn badge(label: &str, bg: rune::Color, fg: rune::Color) -> El {
    el().px(space::S2)
        .py(2.0)
        .radius(radius::SM)
        .fill(bg)
        .child(text(label.to_owned()).font(type_::SECTION).color(fg))
}

fn action_btn(
    key: &'static str,
    label: &'static str,
    p: Palette,
    f: impl Fn(&mut AppState) + 'static,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .h(30.0)
        .px(space::S3)
        .center()
        .radius(radius::MD)
        .fill(p.card)
        .hover(p.card_hover)
        .border(1.0, p.border_subtle)
        .on_press(f)
        .child(text(label).font(type_::LABEL).color(p.text_secondary))
}
