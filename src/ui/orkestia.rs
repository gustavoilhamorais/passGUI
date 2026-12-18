//! The Orkestia Vault's screens: the connection form (in Settings' dialog and in the onboarding),
//! Settings' card, and the inspector for a secret whose value the vault keeps sealed.

use crate::app_state::{AppState, EditorModal, ModalState};
use crate::orkestia::client::{self, SecretDetail, short_time};
use crate::orkestia::state::OrkestiaForm;
use crate::ui::glyphs;
use crate::ui::kit::{self, RADIUS, RADIUS_LG, Tone};
use crate::ui::theme::{Palette, font};
use rune::{
    Color, El, Icon, MotionIntent, Sequence, TextEdit, col, el, icon, row, text, text_input,
};

/// The secret's labels that the inspector shows as a login's fields.
const USER_LABELS: &[&str] = &["username", "login", "user", "email"];
const URL_LABELS: &[&str] = &["url", "website", "host"];

/// The connection form's fields, its test result and its error. `onboarding`: the error is
/// drawn by the onboarding's own block.
pub fn connect_form(form: &OrkestiaForm, p: Palette, shake: &'static [rune::Beat]) -> El {
    let mut c = col()
        .key("orkestia-form")
        .w_full()
        .gap(12.0)
        .child(field(
            "Server",
            "orkestia-url",
            &form.url,
            client::DEFAULT_URL,
            Some(&glyphs::GLOBE),
            false,
            p,
            |s| &mut s.orkestia.form.url,
        ))
        .child(
            row()
                .w_full()
                .gap(10.0)
                .child(
                    field(
                        "Organization",
                        "orkestia-org",
                        &form.organization,
                        "From the API key",
                        Some(&glyphs::HASH),
                        false,
                        p,
                        |s| &mut s.orkestia.form.organization,
                    )
                    .grow(1.0)
                    .w(0.0)
                    .min_w(0.0),
                )
                .child(
                    field(
                        "Mount",
                        "orkestia-mount",
                        &form.mount,
                        client::DEFAULT_MOUNT,
                        Some(&glyphs::LAYERS),
                        false,
                        p,
                        |s| &mut s.orkestia.form.mount,
                    )
                    .w(150.0),
                ),
        )
        .child(field(
            "Folder (optional)",
            "orkestia-prefix",
            &form.prefix,
            "Only paths under it, e.g. team/ops",
            Some(&glyphs::FOLDER),
            false,
            p,
            |s| &mut s.orkestia.form.prefix,
        ))
        .child(field(
            "API key",
            "orkestia-key",
            &form.key,
            if form.report.as_ref().is_some_and(|r| r.key_saved) {
                "Saved in your keyring"
            } else {
                "Paste an Orkestia API key"
            },
            Some(&glyphs::KEY),
            true,
            p,
            |s| &mut s.orkestia.form.key,
        ))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(icon(&glyphs::LOCK, 13.0).color(p.text_faint))
                .child(
                    text(
                        "The key goes into your desktop keyring, never into passGUI's settings \
                         file, and only to this server, over TLS.",
                    )
                    .font(font::CAPTION)
                    .color(p.text_muted)
                    .wrap()
                    .grow(1.0)
                    .min_w(0.0),
                ),
        );
    if let Some(report) = &form.report {
        c = c.child(report_card(report, p));
    }
    if let Some(err) = &form.error {
        c = c.child(
            callout(
                format!("orkestia-error-{}", form.failures),
                &glyphs::ALERT,
                p.danger,
                p.danger_soft,
                err,
                None,
                p,
            )
            .sequence(Sequence::new(shake).release())
            .motion_intent(MotionIntent::JIGGLE),
        );
    }
    c
}

/// What a successful test found.
fn report_card(report: &crate::orkestia::VaultReport, p: Palette) -> El {
    let who = &report.identity;
    let org = if who.organization_name.is_empty() {
        who.organization.clone()
    } else {
        format!(
            "{} · {}",
            who.organization_name,
            short_id(&who.organization)
        )
    };
    let count = match report.secrets {
        1 => "1 secret".to_owned(),
        n if n >= client::MAX_LIST => format!("{n}+ secrets"),
        n => format!("{n} secrets"),
    };
    let rows = vec![
        kit::kv_row(&glyphs::USER, "Signed in as", &who.user, p),
        kit::kv_row(&glyphs::HASH, "Organization", &org, p),
        kit::kv_row(
            &glyphs::LAYERS,
            "Can see",
            &format!("{count} in {}", report.conn.mount),
            p,
        ),
        kit::kv_row(
            &glyphs::SHIELD,
            "Server",
            &format!(
                "{} · {}",
                client::host_of(&report.conn.url).unwrap_or(&report.conn.url),
                if who.server.is_empty() {
                    "MCP"
                } else {
                    &who.server
                }
            ),
            p,
        ),
    ];
    col()
        .key("orkestia-report")
        .w_full()
        .gap(8.0)
        .child(row().gap(6.0).center_y().child(kit::icon_badge(
            &glyphs::SHIELD,
            if report.conn.is_tls() {
                "Connection works · TLS verified"
            } else {
                "Connection works · local test server"
            },
            p.success,
            p.success_soft,
        )))
        .child(kit::group("orkestia-report-rows", rows, p))
}

/// Settings → Orkestia Vault: the connection (or a way to make one), and the switch between
/// the two vaults.
pub fn settings_block(s: &AppState, p: Palette) -> El {
    let (status, caption, controls) = match &s.config.orkestia {
        None => (
            "Not connected".to_owned(),
            "Open your organization's Orkestia Vault in passGUI: its secrets, folders and versions, \
             with the API key kept in your desktop keyring."
                .to_owned(),
            row().child(
                kit::button(
                    "settings-orkestia-connect-btn",
                    "Connect…",
                    None,
                    Tone::Secondary,
                    p,
                )
                .label("Connect to an Orkestia Vault")
                .on_press(|s: &mut AppState| s.open_orkestia_dialog()),
            ),
        ),
        Some(conn) => {
            let open = s.is_orkestia();
            let status = if open {
                format!("Open · {}", conn.describe())
            } else {
                format!("Connected · {}", conn.describe())
            };
            let org = s
                .orkestia
                .open
                .as_ref()
                .map(|o| o.identity.organization_name.clone())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| short_id(&conn.organization));
            let caption = if conn.prefix.is_empty() {
                format!("Organization {org}. API key in your desktop keyring.")
            } else {
                format!(
                    "Organization {org}, folder {}. API key in your desktop keyring.",
                    conn.prefix
                )
            };
            let switch = if open {
                kit::button(
                    "settings-orkestia-use-pass-btn",
                    "Use pass",
                    None,
                    Tone::Secondary,
                    p,
                )
                .label("Go back to the pass store")
                .on_press(|s: &mut AppState| s.use_pass_store())
            } else {
                kit::button(
                    "settings-orkestia-open-btn",
                    "Open",
                    None,
                    Tone::Primary,
                    p,
                )
                .label("Open the Orkestia Vault")
                .on_press(|s: &mut AppState| {
                    if let Some(conn) = s.config.orkestia.clone() {
                        s.config.vault = crate::config::VaultKind::Orkestia;
                        s.save_config();
                        s.open_orkestia(conn);
                    }
                })
            };
            (
                status,
                caption,
                row()
                    .gap(6.0)
                    .center_y()
                    .child(switch)
                    .child(
                        kit::button("settings-orkestia-edit-btn", "Edit…", None, Tone::Ghost, p)
                            .label("Edit the Orkestia Vault connection")
                            .on_press(|s: &mut AppState| s.open_orkestia_dialog()),
                    ),
            )
        }
    };
    col()
        .w_full()
        .gap(8.0)
        .child(
            col()
                .gap(1.0)
                .child(text("Orkestia Vault").font(font::BODY_STRONG).color(p.text))
                .child(
                    text("Your organization's secrets, next to your pass store")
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
                .child(controls),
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

/// The inspector's body for an Orkestia Vault secret: what the vault says of it, and its value
/// when the vault released it (shown by the pass inspector above this).
pub fn secret_fields(
    mut body: El,
    path: &str,
    detail: &SecretDetail,
    sealed: bool,
    p: Palette,
) -> El {
    if sealed {
        body = body.child(sealed_card(path, detail, p));
    }
    let mut login: Vec<El> = Vec::new();
    for (k, v) in &detail.labels {
        let lower = k.to_ascii_lowercase();
        if USER_LABELS.contains(&lower.as_str()) || URL_LABELS.contains(&lower.as_str()) {
            let glyph = if URL_LABELS.contains(&lower.as_str()) {
                &glyphs::GLOBE
            } else {
                &glyphs::USER
            };
            let copy = v.clone();
            login.push(kit::field_row(
                glyph,
                kit::field_label(&title_case(k), p),
                text(v.clone())
                    .font(font::BODY_STRONG)
                    .color(p.text)
                    .truncate(),
                Some(
                    kit::icon_button(
                        format!("copy-label-{lower}"),
                        &glyphs::COPY,
                        &format!("Copy {k}"),
                        p,
                    )
                    .on_press_tx(move |s: &mut AppState, tx| {
                        tx.copy(&copy);
                        s.set_toast("Copied", false);
                    }),
                ),
                p,
            ));
        }
    }
    if !login.is_empty() {
        body = body.child(kit::group("orkestia-login", login, p));
    }

    let mut about = vec![kit::kv_row(
        &glyphs::NOTE,
        "Description",
        if detail.description.is_empty() {
            "—"
        } else {
            &detail.description
        },
        p,
    )];
    let others: Vec<String> = detail
        .labels
        .iter()
        .filter(|(k, _)| {
            let lower = k.to_ascii_lowercase();
            !USER_LABELS.contains(&lower.as_str()) && !URL_LABELS.contains(&lower.as_str())
        })
        .map(|(k, v)| format!("{k}: {v}"))
        .collect();
    if !others.is_empty() {
        about.push(kit::kv_row(&glyphs::HASH, "Labels", &others.join("\n"), p));
    }
    about.push(kit::kv_row(
        &glyphs::SHIELD,
        "Access",
        &access_summary(detail),
        p,
    ));
    if !detail.created_by.is_empty() {
        about.push(kit::kv_row(
            &glyphs::USER,
            "Created by",
            &short_actor(&detail.created_by),
            p,
        ));
    }
    body = body
        .child(section("About", p))
        .child(kit::group("orkestia-about", about, p));

    if !detail.versions.is_empty() {
        let rows: Vec<El> = detail
            .versions
            .iter()
            .rev()
            .take(6)
            .map(|v| version_row(v, detail.version, p))
            .collect();
        let title = format!(
            "Versions · {} of {} kept",
            detail.live_versions(),
            detail.max_versions.max(detail.versions.len() as u64)
        );
        body = body
            .child(section(&title, p))
            .child(kit::group("orkestia-versions", rows, p));
    }
    body
}

fn sealed_card(path: &str, detail: &SecretDetail, p: Palette) -> El {
    let path_for_edit = path.to_owned();
    callout(
        "orkestia-sealed".to_owned(),
        &glyphs::LOCK,
        p.accent_fg,
        p.accent_soft,
        "Sealed by the Orkestia Vault",
        Some(format!(
            "Workflows and agents use this value by reference; the vault doesn't release it to \
             apps. You can still write version {} over it.",
            detail.version + 1
        )),
        p,
    )
    .child(
        kit::button(
            "orkestia-new-version-btn",
            "New version",
            Some(&glyphs::PENCIL),
            Tone::Secondary,
            p,
        )
        .label("Write a new version")
        .on_press(move |s: &mut AppState| {
            let modal = EditorModal::new_version(&path_for_edit);
            s.modal = Some(ModalState::Editor(Box::new(modal)));
        }),
    )
}

fn version_row(v: &client::VersionInfo, current: u64, p: Palette) -> El {
    let (fg, bg, label) = match v.state.as_str() {
        "active" if v.version == current => (p.success, p.success_soft, "current"),
        "active" => (p.text_secondary, p.control, "kept"),
        "deleted" => (p.warning, p.warning_soft, "deleted"),
        "destroyed" => (p.danger, p.danger_soft, "destroyed"),
        other => (p.text_secondary, p.control, other),
    };
    let when = if v.created_at.is_empty() {
        String::new()
    } else {
        short_time(&v.created_at)
    };
    let by = short_actor(&v.created_by);
    row()
        .key(format!("orkestia-version-{}", v.version))
        .w_full()
        .min_h(46.0)
        .pl(16.0)
        .pr(12.0)
        .py(8.0)
        .gap(14.0)
        .center_y()
        .child(
            text(format!("v{}", v.version))
                .font(font::MONO_SMALL)
                .color(p.text)
                .w(30.0),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text(when).font(font::BODY).color(p.text).truncate())
                .child(text(by).font(font::CAPTION).color(p.text_muted).truncate()),
        )
        .child(kit::badge(label, fg, bg))
}

/// "2 rules · sent only to api.example.org" (what `rules` and `usage` say, never a value).
fn access_summary(d: &SecretDetail) -> String {
    let rules = match d.rules {
        0 => "Organization defaults".to_owned(),
        1 => "1 access rule".to_owned(),
        n => format!("{n} access rules"),
    };
    if d.allowed_hosts.is_empty() {
        rules
    } else {
        format!("{rules} · sent only to {}", d.allowed_hosts.join(", "))
    }
}

/// `member:3e8a…` → "member 3e8a61f2".
fn short_actor(actor: &str) -> String {
    match actor.split_once(':') {
        Some((kind, id)) => format!("{kind} {}", short_id(id)),
        None => short_id(actor),
    }
}

fn short_id(id: &str) -> String {
    id.chars().filter(|c| *c != '-').take(8).collect()
}

fn title_case(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

fn section(label: &str, p: Palette) -> El {
    row()
        .w_full()
        .pt(6.0)
        .px(4.0)
        .child(kit::overline(label, p))
}

/// A tinted box with an icon, a title and a body.
fn callout(
    key: String,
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

/// A labelled one-line field on the Orkestia form.
#[allow(clippy::too_many_arguments)]
fn field(
    label: &str,
    key: &'static str,
    edit: &TextEdit,
    placeholder: &str,
    glyph: Option<&'static Icon>,
    secure: bool,
    p: Palette,
    accessor: fn(&mut AppState) -> &mut TextEdit,
) -> El {
    let mut input = text_input(edit, font::BODY)
        .key(key)
        .label(label.to_owned())
        .placeholder(placeholder.to_owned(), p.text_faint)
        .single_line()
        .color(p.text)
        .caret_color(p.accent)
        .selection_color(p.accent_soft)
        .no_focus_ring()
        .grow(1.0)
        .on_edit(accessor);
    if secure {
        input = input.secure();
    }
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
        .cursor(rune::Cursor::Text);
    if let Some(g) = glyph {
        b = b.child(icon(g, 16.0).color(p.text_muted));
    }
    col()
        .w_full()
        .gap(6.0)
        .child(
            text(label.to_owned())
                .font(font::LABEL)
                .color(p.text_secondary),
        )
        .child(b.child(input))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summarizes_access_and_actors() {
        let mut d = SecretDetail::default();
        assert_eq!(access_summary(&d), "Organization defaults");
        d.rules = 2;
        d.allowed_hosts = vec!["api.example.org".into()];
        assert_eq!(
            access_summary(&d),
            "2 access rules · sent only to api.example.org"
        );
        assert_eq!(short_actor("member:3e8a61f2c4d07b95"), "member 3e8a61f2");
        assert_eq!(short_id("0f1e2d3c-4b5a-6978"), "0f1e2d3c");
        assert_eq!(title_case("username"), "Username");
    }
}
