use crate::app_state::{AppState, EditorModal, ModalState, RenameModal};
use crate::generator::assess_strength;
use crate::pass_format::{EntryKind, ParsedEntry, PasskeyFields};
use crate::totp::TotpConfig;
use crate::ui::Layout;
use crate::ui::glyphs;
use crate::ui::icons::brand_mark_pixels;
use crate::ui::kit::{self, RADIUS_LG, Tone};
use crate::ui::theme::{Palette, font};
use rune::{Align, El, Icon, ScrollSpec, TextEdit, col, el, icon, row, text};

const CONTENT_MAX_W: f32 = 720.0;

/// The open entry, or what stands in for it. In the narrow layout it replaces the list, so
/// every state it shows has a way back.
pub fn detail_pane(s: &AppState, p: Palette, layout: Layout) -> El {
    let Some(path) = &s.selected_path else {
        return empty_hero(s, p);
    };
    let narrow = layout == Layout::Narrow;

    if s.decrypting {
        let (title, body) = if s.is_orkestia() {
            ("Opening…", format!("Asking the Orkestia Vault for {path}"))
        } else {
            (
                "Decrypting…",
                format!("Waiting for gpg-agent to open {path}"),
            )
        };
        return with_back(
            narrow,
            p,
            centered_state(
                "detail-decrypting",
                &glyphs::KEY,
                p.accent_fg,
                title,
                &body,
                None,
                p,
            ),
        );
    }

    // An Orkestia Vault secret whose value stays sealed: its metadata only.
    if s.is_orkestia()
        && s.active_entry.is_none()
        && let Some(opened) = s.orkestia.secret.as_deref().filter(|o| o.path == *path)
    {
        return render_vault_secret(path, None, Some(opened), s, p, narrow);
    }

    let Some(entry) = &s.active_entry else {
        let p_clone = path.clone();
        return with_back(
            narrow,
            p,
            centered_state(
                "detail-locked",
                &glyphs::LOCK,
                p.text_muted,
                path,
                "This entry is encrypted. Decrypt it with your GPG key to view it.",
                Some(
                    kit::button(
                        "unlock-entry-btn",
                        "Decrypt",
                        Some(&glyphs::KEY),
                        Tone::Primary,
                        p,
                    )
                    .label("Decrypt Entry")
                    .on_press(move |s: &mut AppState| s.select_entry(p_clone.clone())),
                ),
                p,
            ),
        );
    };

    if s.is_orkestia() {
        let opened = s.orkestia.secret.as_deref().filter(|o| o.path == *path);
        return render_vault_secret(path, Some(entry), opened, s, p, narrow);
    }
    render_entry_detail(path, entry, s, p, narrow)
}

/// An Orkestia Vault secret: its value as a pass entry when the vault released it, then what
/// the vault says of it (labels, access, versions).
fn render_vault_secret(
    path: &str,
    entry: Option<&ParsedEntry>,
    opened: Option<&crate::orkestia::OpenedSecret>,
    s: &AppState,
    p: Palette,
    narrow: bool,
) -> El {
    let (folder, title) = match path.rsplit_once('/') {
        Some((f, n)) => (f, n),
        None => ("", path),
    };
    let path_for_edit = path.to_owned();
    let entry_for_edit = entry.cloned();
    let path_for_del = path.to_owned();
    let crumbs = if folder.is_empty() {
        "Orkestia Vault".to_owned()
    } else {
        format!(
            "Orkestia Vault / {}",
            folder.split('/').collect::<Vec<_>>().join(" / ")
        )
    };
    let mut toolbar = row()
        .key("detail-header")
        .w_full()
        .max_w(CONTENT_MAX_W)
        .h(52.0)
        .gap(4.0)
        .center_y();
    if narrow {
        toolbar = toolbar.child(back_button(p)).child(el().w(2.0));
    }
    let toolbar = toolbar
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .gap(6.0)
                .center_y()
                .child(icon(&glyphs::VAULT, 14.0).color(p.text_faint))
                .child(
                    text(crumbs)
                        .key("detail-breadcrumb")
                        .font(font::CAPTION)
                        .color(p.text_muted)
                        .min_w(0.0)
                        .truncate(),
                ),
        )
        .child(
            kit::button(
                "edit-entry-btn",
                if entry.is_some() {
                    "Edit"
                } else {
                    "New version"
                },
                Some(&glyphs::PENCIL),
                Tone::Secondary,
                p,
            )
            .h(30.0)
            .on_press(move |s: &mut AppState| {
                let modal = match &entry_for_edit {
                    Some(e) => EditorModal::from_existing(&path_for_edit, e),
                    None => EditorModal::new_version(&path_for_edit),
                };
                s.modal = Some(ModalState::Editor(Box::new(modal)));
            }),
        )
        .child(el().w(1.0).h(18.0).ml(4.0).mr(4.0).fill(p.divider))
        .child(
            kit::tinted_icon_button(
                "delete-entry-btn",
                &glyphs::TRASH,
                "Delete Entry",
                p.danger,
                rune::Color::TRANSPARENT,
                p.danger_soft,
            )
            .on_press(move |s: &mut AppState| {
                s.modal = Some(ModalState::ConfirmDelete {
                    path: path_for_del.clone(),
                });
            }),
        );

    let version = opened.map_or(0, |o| o.detail.version);
    let mut badges = row().gap(6.0).center_y().child(kit::icon_badge(
        &glyphs::VAULT,
        "Orkestia Vault",
        p.accent_fg,
        p.accent_soft,
    ));
    if version > 0 {
        badges = badges.child(kit::badge(
            &format!("v{version}"),
            p.text_secondary,
            p.control,
        ));
    }
    if opened.is_some_and(|o| o.sealed) {
        badges = badges.child(kit::icon_badge(
            &glyphs::LOCK,
            "Sealed",
            p.text_secondary,
            p.control,
        ));
    }
    let hero = row()
        .key("detail-hero")
        .w_full()
        .pt(8.0)
        .pb(22.0)
        .gap(16.0)
        .center_y()
        .child(kit::avatar(title, 56.0, p))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(6.0)
                .child(
                    text(title.to_owned())
                        .key("detail-title")
                        .font(font::DISPLAY)
                        .color(p.text)
                        .truncate(),
                )
                .child(
                    row().gap(8.0).center_y().child(badges).child(
                        text(path.to_owned())
                            .font(font::CAPTION)
                            .color(p.text_faint)
                            .truncate(),
                    ),
                ),
        );

    let mut body = col()
        .key("detail-body")
        .w_full()
        .max_w(CONTENT_MAX_W)
        .gap(14.0);
    if let Some(entry) = entry {
        body = structured_fields(body, entry, s, p);
    }
    if let Some(o) = opened {
        body = crate::ui::orkestia::secret_fields(body, path, &o.detail, o.sealed, p);
    }

    col()
        .key("detail-pane")
        .grow(1.0)
        .h_full()
        .min_w(0.0)
        .pl(if narrow { 12.0 } else { 28.0 })
        .pr(if narrow { 8.0 } else { 20.0 })
        .pt(8.0)
        .fill(p.bg)
        .child(toolbar)
        .child(
            col()
                .key("detail-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .pr(8.0)
                .pb(24.0)
                .scroll(ScrollSpec::default())
                .child(hero)
                .child(body),
        )
}

/// Back to the list, closing the entry (narrow layout).
fn back_button(p: Palette) -> El {
    kit::icon_button(
        "detail-back-btn",
        &glyphs::CHEVRON_LEFT,
        "Back to the list",
        p,
    )
    .on_press(|s: &mut AppState| s.close_entry())
}

/// A centred state with the back button over its top-left corner when `narrow`.
fn with_back(narrow: bool, p: Palette, state: El) -> El {
    if narrow {
        state.child(back_button(p).absolute(12.0, 19.0))
    } else {
        state
    }
}

fn centered_state(
    key: &'static str,
    glyph: &'static Icon,
    glyph_color: rune::Color,
    title: &str,
    body: &str,
    action: Option<El>,
    p: Palette,
) -> El {
    let mut c = col()
        .key(key)
        .grow(1.0)
        .h_full()
        .center()
        .gap(12.0)
        .px(32.0)
        .fill(p.bg)
        .child(
            el().size(56.0, 56.0)
                .radius(RADIUS_LG + 4.0)
                .center()
                .fill(p.card)
                .border(1.0, p.border_subtle)
                .shadow(2.0, 8.0, p.shadow.alpha(0.2))
                .child(icon(glyph, 24.0).color(glyph_color)),
        )
        .child(text(title.to_owned()).font(font::TITLE).color(p.text))
        .child(
            text(body.to_owned())
                .font(font::BODY)
                .color(p.text_muted)
                .wrap()
                .align(Align::Center)
                .max_w(360.0),
        );
    if let Some(a) = action {
        c = c.child(el().pt(4.0).child(a));
    }
    c
}

fn empty_hero(s: &AppState, p: Palette) -> El {
    let hint = |keys: &[&str], label: &str| {
        row()
            .w_full()
            .h(30.0)
            .gap(12.0)
            .center_y()
            .child(
                text(label.to_owned())
                    .font(font::BODY)
                    .color(p.text_secondary)
                    .grow(1.0),
            )
            .child(kit::shortcut(keys, p))
    };
    col()
        .key("detail-empty")
        .grow(1.0)
        .h_full()
        .center()
        .gap(14.0)
        .fill(p.bg)
        .child(
            el().size(76.0, 76.0)
                .radius(19.0)
                .shadow(8.0, 24.0, p.shadow.alpha(0.45))
                .pixels(brand_mark_pixels()),
        )
        .child(el().h(4.0))
        .child(text("Nothing selected").font(font::DISPLAY).color(p.text))
        .child(
            text(if s.is_orkestia() {
                format!(
                    "Pick one of the {} secrets this API key can see, or create a new one. Only paths and metadata are listed.",
                    s.entries.len()
                )
            } else {
                format!(
                    "Pick one of your {} items, or create a new one. Secrets stay encrypted until you open them.",
                    s.entries.len()
                )
            })
            .font(font::BODY)
            .color(p.text_muted)
            .wrap()
            .align(Align::Center)
            .max_w(340.0),
        )
        .child(
            col()
                .w(280.0)
                .mt(10.0)
                .padding(10.0)
                .gap(2.0)
                .radius(RADIUS_LG)
                .fill(p.card)
                .border(1.0, p.border_subtle)
                .child(hint(&[kit::MOD, "K"], "Search"))
                .child(hint(&[kit::MOD, "N"], "New item"))
                .child(hint(&[kit::MOD, "G"], "Generate password"))
                .child(hint(&[kit::MOD, "L"], "Lock vault")),
        )
}

fn kind_glyph(kind: EntryKind) -> &'static Icon {
    match kind {
        EntryKind::Login => &glyphs::KEY,
        EntryKind::Card => &glyphs::CARD,
        EntryKind::Identity => &glyphs::USER,
        EntryKind::SshKey => &glyphs::TERMINAL,
        EntryKind::Note => &glyphs::NOTE,
        EntryKind::Passkey => &glyphs::SHIELD,
    }
}

fn render_entry_detail(
    path: &str,
    entry: &ParsedEntry,
    s: &AppState,
    p: Palette,
    narrow: bool,
) -> El {
    let (folder, title) = match path.rsplit_once('/') {
        Some((f, n)) => (f, n),
        None => ("", path),
    };

    let path_for_edit = path.to_owned();
    let entry_for_edit = entry.clone();
    let path_for_rename = path.to_owned();
    let path_for_dup = path.to_owned();
    let path_for_del = path.to_owned();

    // One text, so a deep folder truncates instead of running under the toolbar's buttons.
    let crumbs = if folder.is_empty() {
        "Root".to_owned()
    } else {
        folder.split('/').collect::<Vec<_>>().join(" / ")
    };
    let breadcrumb = row()
        .grow(1.0)
        .min_w(0.0)
        .gap(6.0)
        .center_y()
        .child(icon(&glyphs::FOLDER, 14.0).color(p.text_faint))
        .child(
            text(crumbs)
                .key("detail-breadcrumb")
                .font(font::CAPTION)
                .color(p.text_muted)
                .min_w(0.0)
                .truncate(),
        );

    let mut toolbar = row()
        .key("detail-header")
        .w_full()
        // Its buttons end where the fields below end, not at a wide window's far edge.
        .max_w(CONTENT_MAX_W)
        .h(52.0)
        .gap(4.0)
        .center_y();
    if narrow {
        toolbar = toolbar.child(back_button(p)).child(el().w(2.0));
    }
    let toolbar = toolbar
        .child(breadcrumb)
        .child(
            kit::button(
                "edit-entry-btn",
                "Edit",
                Some(&glyphs::PENCIL),
                Tone::Secondary,
                p,
            )
            .h(30.0)
            .on_press(move |s: &mut AppState| {
                let modal = EditorModal::from_existing(&path_for_edit, &entry_for_edit);
                s.modal = Some(ModalState::Editor(Box::new(modal)));
            }),
        )
        .child(el().w(4.0))
        .child(
            kit::icon_button(
                "rename-entry-btn",
                &glyphs::FOLDER_MOVE,
                "Move or rename",
                p,
            )
            .on_press(move |s: &mut AppState| {
                s.modal = Some(ModalState::Rename(Box::new(RenameModal {
                    old_path: path_for_rename.clone(),
                    new_path: TextEdit::new(&path_for_rename),
                    duplicate: false,
                })));
            }),
        )
        .child(
            kit::icon_button("dup-entry-btn", &glyphs::DUPLICATE, "Duplicate", p).on_press(
                move |s: &mut AppState| {
                    s.modal = Some(ModalState::Rename(Box::new(RenameModal {
                        old_path: path_for_dup.clone(),
                        new_path: TextEdit::new(format!("{path_for_dup}-copy")),
                        duplicate: true,
                    })));
                },
            ),
        )
        .child({
            let b = kit::icon_button(
                "toggle-raw-btn",
                if s.show_raw {
                    &glyphs::ROWS
                } else {
                    &glyphs::CODE
                },
                if s.show_raw {
                    "Show structured fields"
                } else {
                    "Show raw pass entry"
                },
                p,
            );
            let b = if s.show_raw { b.fill(p.accent_soft) } else { b };
            b.on_press(|s: &mut AppState| s.show_raw = !s.show_raw)
        })
        .child(el().w(1.0).h(18.0).ml(4.0).mr(4.0).fill(p.divider))
        .child(
            kit::tinted_icon_button(
                "delete-entry-btn",
                &glyphs::TRASH,
                "Delete Entry",
                p.danger,
                rune::Color::TRANSPARENT,
                p.danger_soft,
            )
            .on_press(move |s: &mut AppState| {
                s.modal = Some(ModalState::ConfirmDelete {
                    path: path_for_del.clone(),
                });
            }),
        );

    let hero = row()
        .key("detail-hero")
        .w_full()
        .pt(8.0)
        .pb(22.0)
        .gap(16.0)
        .center_y()
        .child(kit::avatar(title, 56.0, p))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(6.0)
                .child(
                    text(title.to_owned())
                        .key("detail-title")
                        .font(font::DISPLAY)
                        .color(p.text)
                        .truncate(),
                )
                .child(
                    row()
                        .gap(6.0)
                        .center_y()
                        .child(kit::icon_badge(
                            kind_glyph(entry.kind),
                            entry.kind.label(),
                            p.accent_fg,
                            p.accent_soft,
                        ))
                        .child(
                            text(format!("{path}.gpg"))
                                .font(font::CAPTION)
                                .color(p.text_faint)
                                .truncate(),
                        ),
                ),
        );

    let mut body = col()
        .key("detail-body")
        .w_full()
        .max_w(CONTENT_MAX_W)
        .gap(14.0);

    if s.show_raw {
        body = body.child(
            col()
                .key("raw-card")
                .w_full()
                .padding(16.0)
                .gap(10.0)
                .radius(RADIUS_LG)
                .fill(p.input_bg)
                .border(1.0, p.border_subtle)
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(icon(&glyphs::CODE, 15.0).color(p.text_muted))
                        .child(kit::overline("Raw pass entry", p)),
                )
                .child(if s.password_revealed {
                    text(entry.raw.as_str().to_owned())
                        .font(font::MONO_SMALL)
                        .color(p.text)
                        .wrap()
                } else {
                    text("Hidden. Reveal the password to show the raw plaintext.")
                        .font(font::BODY)
                        .color(p.text_muted)
                }),
        );
    } else {
        body = structured_fields(body, entry, s, p);
    }

    col()
        .key("detail-pane")
        .grow(1.0)
        .h_full()
        .min_w(0.0)
        .pl(if narrow { 12.0 } else { 28.0 })
        .pr(if narrow { 8.0 } else { 20.0 })
        .pt(8.0)
        .fill(p.bg)
        .child(toolbar)
        .child(
            col()
                .key("detail-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .pr(8.0)
                .pb(24.0)
                .scroll(ScrollSpec::default())
                .child(hero)
                .child(body),
        )
}

fn structured_fields(mut body: El, entry: &ParsedEntry, s: &AppState, p: Palette) -> El {
    let mut credentials: Vec<El> = Vec::new();

    if let Some(username) = &entry.username {
        let u_copy = username.clone();
        credentials.push(kit::field_row(
            &glyphs::USER,
            kit::field_label("Username", p),
            text(username.clone())
                .font(font::BODY_STRONG)
                .color(p.text)
                .truncate(),
            Some(
                kit::icon_button("copy-username-btn", &glyphs::COPY, "Copy username", p)
                    .on_press_tx(move |s: &mut AppState, tx| {
                        tx.copy(&u_copy);
                        s.set_toast("Username copied", false);
                    }),
            ),
            p,
        ));
    }

    if !entry.secret.is_empty() {
        let health = assess_strength(&entry.secret);
        let display_secret = if s.password_revealed {
            entry.secret.as_str().to_owned()
        } else {
            "•".repeat(entry.secret.chars().count().clamp(8, 20))
        };
        let secret_for_copy = entry.secret.as_str().to_owned();
        let label = row()
            .gap(8.0)
            .center_y()
            .child(kit::field_label("Password", p))
            .child(kit::strength_meter(health.level, 4.0, p).w(52.0))
            .child(
                text(format!(
                    "{} · {:.0} bits",
                    health.level.label(),
                    health.entropy_bits
                ))
                .font(font::CAPTION)
                .color(kit::strength_color(health.level, p)),
            );
        credentials.push(
            kit::field_row(
                &glyphs::KEY,
                label,
                text(display_secret)
                    .key("detail-password-value")
                    .font(font::MONO)
                    .color(p.text)
                    .truncate(),
                Some(
                    row()
                        .gap(2.0)
                        .child(
                            kit::icon_button(
                                "reveal-password-btn",
                                if s.password_revealed {
                                    &glyphs::EYE_OFF
                                } else {
                                    &glyphs::EYE
                                },
                                if s.password_revealed {
                                    "Hide password"
                                } else {
                                    "Reveal password"
                                },
                                p,
                            )
                            .on_press(|s: &mut AppState| {
                                s.password_revealed = !s.password_revealed
                            }),
                        )
                        .child(
                            kit::tinted_icon_button(
                                "copy-password-btn",
                                &glyphs::COPY,
                                "Copy Password",
                                p.accent_fg,
                                p.accent_soft,
                                p.card_selected,
                            )
                            .on_press_tx(
                                move |s: &mut AppState, tx| {
                                    s.copy_secret_text(tx, &secret_for_copy, "Password copied");
                                },
                            ),
                        ),
                ),
                p,
            )
            .key("secret-card"),
        );
    }

    if let Some(totp_raw) = &entry.totp {
        credentials.push(match TotpConfig::parse(totp_raw) {
            Ok(cfg) => {
                let live = cfg.generate_now();
                let formatted = match live.code.len() {
                    6 => format!("{} {}", &live.code[..3], &live.code[3..]),
                    8 => format!("{} {}", &live.code[..4], &live.code[4..]),
                    _ => live.code.clone(),
                };
                let code_copy = live.code.clone();
                let urgent = live.remaining_secs <= 5;
                let ring_color = if urgent { p.danger } else { p.success };
                let frac = (live.remaining_secs as f32 / live.period.max(1) as f32).clamp(0.0, 1.0);
                let ring = el()
                    .size(18.0, 18.0)
                    .radius(9.0)
                    .center()
                    .fill(p.divider)
                    .conic_gradient(
                        [0.5, 0.5],
                        0.0,
                        [
                            (0.0, ring_color),
                            (frac, ring_color),
                            ((frac + 0.002).min(1.0), p.divider),
                            (1.0, p.divider),
                        ],
                    )
                    .child(el().size(12.0, 12.0).radius(6.0).fill(p.card));
                kit::field_row(
                    &glyphs::TIMER,
                    kit::field_label("One-time code", p),
                    row()
                        .gap(10.0)
                        .center_y()
                        .child(
                            text(formatted)
                                .key("totp-code-value")
                                .font(font::MONO)
                                .color(if urgent { p.danger } else { p.text }),
                        )
                        .child(ring)
                        .child(
                            text(format!("{}s", live.remaining_secs))
                                .font(font::COUNT)
                                .color(p.text_muted),
                        ),
                    Some(
                        kit::tinted_icon_button(
                            "copy-totp-btn",
                            &glyphs::COPY,
                            "Copy TOTP",
                            p.success,
                            p.success_soft,
                            p.success_soft.alpha(0.3),
                        )
                        .on_press_tx(move |s: &mut AppState, tx| {
                            s.copy_secret_text(tx, &code_copy, "One-time code copied");
                        }),
                    ),
                    p,
                )
                .key("totp-card")
            }
            Err(err) => kit::field_row(
                &glyphs::ALERT,
                kit::field_label("One-time code", p),
                text(format!("Invalid TOTP: {err}"))
                    .font(font::BODY)
                    .color(p.danger)
                    .wrap(),
                None,
                p,
            )
            .key("totp-card-err"),
        });
    }

    for (i, url) in entry.urls.iter().enumerate() {
        let u_copy = url.clone();
        credentials.push(kit::field_row(
            &glyphs::GLOBE,
            kit::field_label("Website", p),
            text(url.clone())
                .font(font::BODY)
                .color(p.accent_fg)
                .truncate(),
            Some(
                kit::icon_button(format!("copy-url-{i}"), &glyphs::COPY, "Copy URL", p)
                    .on_press_tx(move |s: &mut AppState, tx| {
                        tx.copy(&u_copy);
                        s.set_toast("URL copied", false);
                    }),
            ),
            p,
        ));
    }

    if !credentials.is_empty() {
        body = body.child(kit::group("credentials-card", credentials, p));
    }

    if let Some(card) = &entry.card {
        let mut rows = Vec::new();
        if let Some(h) = &card.cardholder_name {
            rows.push(kit::kv_row(&glyphs::USER, "Cardholder", h, p));
        }
        if let Some(b) = &card.brand {
            rows.push(kit::kv_row(&glyphs::CARD, "Brand", b, p));
        }
        if card.exp_month.is_some() || card.exp_year.is_some() {
            let exp = format!(
                "{} / {}",
                card.exp_month.as_deref().unwrap_or("--"),
                card.exp_year.as_deref().unwrap_or("----")
            );
            rows.push(kit::kv_row(&glyphs::TIMER, "Expires", &exp, p));
        }
        if let Some(code) = &card.code {
            let shown = if s.password_revealed {
                code.as_str()
            } else {
                "•••"
            };
            rows.push(kit::kv_row(&glyphs::SHIELD, "Security code", shown, p));
        }
        if !rows.is_empty() {
            body =
                body.child(section("Payment card", p))
                    .child(kit::group("card-details", rows, p));
        }
    }

    if let Some(ssh) = &entry.ssh {
        let mut rows = Vec::new();
        if let Some(fp) = &ssh.fingerprint {
            rows.push(kit::field_row(
                &glyphs::HASH,
                kit::field_label("Fingerprint", p),
                text(fp.clone()).font(font::MONO_SMALL).color(p.text).wrap(),
                None,
                p,
            ));
        }
        if let Some(pk) = &ssh.public_key {
            let pk_copy = pk.clone();
            rows.push(kit::field_row(
                &glyphs::TERMINAL,
                kit::field_label("Public key", p),
                text(pk.clone()).font(font::MONO_SMALL).color(p.text).wrap(),
                Some(
                    kit::icon_button("copy-ssh-pub-btn", &glyphs::COPY, "Copy public key", p)
                        .on_press_tx(move |s: &mut AppState, tx| {
                            tx.copy(&pk_copy);
                            s.set_toast("Public key copied", false);
                        }),
                ),
                p,
            ));
        }
        if !rows.is_empty() {
            body = body
                .child(section("SSH key", p))
                .child(kit::group("ssh-details", rows, p));
        }
    }

    if let Some(pk) = &entry.passkey {
        body = body.child(section("Passkey", p)).child(kit::group(
            "passkey-details",
            passkey_rows(pk, s, p),
            p,
        ));
    }

    if !entry.identity.is_empty() || !entry.custom_fields.is_empty() {
        let rows = entry
            .identity
            .iter()
            .chain(entry.custom_fields.iter())
            .map(|(k, v)| kit::kv_row(&glyphs::HASH, k, v, p))
            .collect();
        body = body
            .child(section("Fields", p))
            .child(kit::group("custom-fields-card", rows, p));
    }

    if !entry.notes.trim().is_empty() {
        body = body.child(section("Notes", p)).child(
            col()
                .key("notes-card")
                .w_full()
                .padding(16.0)
                .radius(RADIUS_LG)
                .fill(p.card)
                .border(1.0, p.border_subtle)
                .child(
                    text(entry.notes.trim().to_owned())
                        .font(font::BODY)
                        .color(p.text_secondary)
                        .wrap()
                        .selectable(true),
                ),
        );
    }

    body
}

fn passkey_rows(pk: &PasskeyFields, s: &AppState, p: Palette) -> Vec<El> {
    let account = pk
        .user_name
        .clone()
        .or_else(|| pk.user_display_name.clone())
        .unwrap_or_else(|| "No account name".to_owned());
    let delete_path = s.selected_path.clone().unwrap_or_default();
    let export_path = delete_path.clone();
    let mut rows = vec![
        kit::field_row(
            &glyphs::SHIELD,
            kit::field_label(&format!("Passkey for {}", pk.rp_id), p),
            text(account)
                .key("passkey-account")
                .font(font::BODY_STRONG)
                .color(p.text)
                .truncate(),
            Some(
                row()
                    .gap(2.0)
                    .child(
                        kit::icon_button(
                            "rename-passkey-btn",
                            &glyphs::PENCIL,
                            "Rename passkey",
                            p,
                        )
                        .on_press(|s: &mut AppState| s.open_rename_passkey()),
                    )
                    .child(
                        kit::icon_button("export-passkey-btn", &glyphs::PUSH, "Export passkey", p)
                            .on_press(move |s: &mut AppState| {
                                s.modal = Some(ModalState::ExportPasskeys {
                                    single: Some(export_path.clone()),
                                })
                            }),
                    )
                    .child(
                        kit::icon_button("delete-passkey-btn", &glyphs::TRASH, "Delete passkey", p)
                            .on_press(move |s: &mut AppState| {
                                s.modal = Some(ModalState::ConfirmDeletePasskey {
                                    path: delete_path.clone(),
                                })
                            }),
                    ),
            ),
            p,
        )
        .key("passkey-card"),
    ];
    if !pk.algorithm.is_empty() {
        rows.push(kit::kv_row(&glyphs::HASH, "Algorithm", &pk.algorithm, p));
    }
    if let Some(created) = &pk.created {
        let day = created.get(..10).unwrap_or(created);
        rows.push(kit::kv_row(&glyphs::TIMER, "Created", day, p));
    }
    let id = pk.credential_id.clone();
    let short = if id.chars().count() > 22 {
        let head: String = id.chars().take(12).collect();
        let tail: String = id
            .chars()
            .rev()
            .take(6)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        format!("{head}…{tail}")
    } else {
        id.clone()
    };
    rows.push(kit::field_row(
        &glyphs::HASH,
        kit::field_label("Credential ID", p),
        text(short).font(font::MONO_SMALL).color(p.text).truncate(),
        Some(
            kit::icon_button(
                "copy-credential-id-btn",
                &glyphs::COPY,
                "Copy credential ID",
                p,
            )
            .on_press_tx(move |s: &mut AppState, tx| {
                tx.copy(&id);
                s.set_toast("Credential ID copied", false);
            }),
        ),
        p,
    ));
    rows
}

fn section(label: &str, p: Palette) -> El {
    row()
        .w_full()
        .pt(6.0)
        .px(4.0)
        .child(kit::overline(label, p))
}
