//! The connection form, in Settings' dialog and in the onboarding. The API key is all it needs;
//! the server, organization, mount and folder are under "Advanced".

use super::{busy_button, callout, caption, count_words, dialog_footer, error_callout, line_field};
use crate::app_state::AppState;
use crate::orkestia::VaultReport;
use crate::orkestia::client;
use crate::orkestia::state::OrkestiaForm;
use crate::ui::glyphs;
use crate::ui::kit::{self, RADIUS_SM, Tone};
use crate::ui::modals::shell_closing;
use crate::ui::theme::{Palette, font};
use rune::{Cursor, El, col, el, icon, row, text};

/// Closes the dialog: back to Settings when that's where it came from.
fn close(s: &mut AppState) {
    if s.is_orkestia() {
        s.modal = None;
    } else {
        s.open_settings();
    }
}

pub(super) fn dialog(s: &AppState, p: Palette) -> El {
    let form = &s.orkestia.form;
    let mut buttons = Vec::new();
    if s.config.orkestia.is_some() {
        buttons.push(
            kit::button(
                "orkestia-disconnect-btn",
                "Disconnect",
                None,
                Tone::Danger,
                p,
            )
            .label("Disconnect and delete the saved API key")
            .on_press(|s: &mut AppState| s.orkestia_disconnect()),
        );
        buttons.push(el().grow(1.0));
    }
    buttons
        .push(kit::button("orkestia-cancel-btn", "Cancel", None, Tone::Ghost, p).on_press(close));
    buttons.push(if form.busy == Some("Testing…") {
        busy_button("orkestia-test-btn", "Testing…", p)
    } else {
        kit::button(
            "orkestia-test-btn",
            "Test connection",
            Some(&glyphs::SHIELD),
            Tone::Secondary,
            p,
        )
        .on_press(|s: &mut AppState| s.orkestia_test())
    });
    buttons.push(if form.busy == Some("Connecting…") {
        busy_button("orkestia-connect-btn", "Connecting…", p)
    } else {
        kit::button(
            "orkestia-connect-btn",
            "Connect",
            Some(&glyphs::VAULT),
            Tone::Primary,
            p,
        )
        .on_press(|s: &mut AppState| s.orkestia_connect())
    });
    shell_closing(
        "orkestia-modal",
        (&glyphs::VAULT, p.accent_fg, p.accent_soft),
        "Connect to the Orkestia Vault",
        Some("With an API key of your organization"),
        540.0,
        None,
        fields(form, p),
        dialog_footer(error(form, p), buttons),
        p,
        close,
    )
}

/// The form's fields, its test result and its error, for the onboarding.
pub fn connect_form(form: &OrkestiaForm, p: Palette) -> El {
    let c = fields(form, p);
    match error(form, p) {
        Some(error) => c.child(error),
        None => c,
    }
}

fn error(form: &OrkestiaForm, p: Palette) -> Option<El> {
    form.error
        .as_ref()
        .map(|e| error_callout(e, form.failures, p))
}

fn fields(form: &OrkestiaForm, p: Palette) -> El {
    // Left empty, the key saved for this server and organization is used.
    let account = form.connection().normalized().account();
    let saved = form.saved_account.as_ref() == Some(&account)
        || form.report.as_ref().is_some_and(|r| r.key_saved);
    let placeholder = if saved {
        "Saved in your keyring"
    } else {
        "Paste an Orkestia API key"
    };
    let mut c = col()
        .key("orkestia-form")
        .w_full()
        .gap(12.0)
        // A secure model: the field masks itself.
        .child(line_field(
            "API key",
            "orkestia-key",
            &form.key,
            placeholder,
            Some(&glyphs::KEY),
            p,
            |s| &mut s.orkestia.form.key,
        ))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(icon(&glyphs::LOCK, 13.0).color(p.text_faint))
                .child(
                    caption(
                        "The key goes into your desktop keyring, never into passGUI's settings \
                         file, and only to this server, over TLS.",
                        p,
                    )
                    .grow(1.0)
                    .min_w(0.0),
                ),
        )
        .child(advanced_toggle(form.advanced, p));
    if form.advanced {
        c = c
            .child(line_field(
                "Server",
                "orkestia-url",
                &form.url,
                client::DEFAULT_URL,
                Some(&glyphs::GLOBE),
                p,
                |s| &mut s.orkestia.form.url,
            ))
            .child(
                row()
                    .w_full()
                    .gap(10.0)
                    .child(
                        line_field(
                            "Organization",
                            "orkestia-org",
                            &form.organization,
                            "From the API key",
                            Some(&glyphs::HASH),
                            p,
                            |s| &mut s.orkestia.form.organization,
                        )
                        .grow(1.0)
                        .w(0.0)
                        .min_w(0.0),
                    )
                    .child(
                        line_field(
                            "Mount",
                            "orkestia-mount",
                            &form.mount,
                            client::DEFAULT_MOUNT,
                            Some(&glyphs::LAYERS),
                            p,
                            |s| &mut s.orkestia.form.mount,
                        )
                        .w(150.0),
                    ),
            )
            .child(line_field(
                "Folder (optional)",
                "orkestia-prefix",
                &form.prefix,
                "Only paths under it, like team/ops",
                Some(&glyphs::FOLDER),
                p,
                |s| &mut s.orkestia.form.prefix,
            ));
    }
    if let Some(report) = &form.report {
        c = c.child(report_card(report, p));
    }
    c
}

fn advanced_toggle(open: bool, p: Palette) -> El {
    row()
        .key("orkestia-advanced")
        .role("button")
        .label("Advanced")
        .checked(open)
        .h(28.0)
        .px(4.0)
        .gap(6.0)
        .center_y()
        .radius(RADIUS_SM)
        .hover_fill(p.ghost_hover)
        .cursor(Cursor::Pointer)
        .preserve_focus_on_press(true)
        .on_press(|s: &mut AppState| s.orkestia.form.advanced = !s.orkestia.form.advanced)
        .child(
            icon(
                if open {
                    &glyphs::CHEVRON_DOWN
                } else {
                    &glyphs::CHEVRON_RIGHT
                },
                14.0,
            )
            .color(p.text_muted),
        )
        .child(text("Advanced").font(font::LABEL).color(p.text_secondary))
        .child(
            text("Server, organization, mount and folder")
                .font(font::CAPTION)
                .color(p.text_faint),
        )
}

/// What a successful test found.
fn report_card(report: &VaultReport, p: Palette) -> El {
    let who = &report.identity;
    let org = if who.organization_name.is_empty() {
        who.organization.clone()
    } else {
        format!(
            "{} · {}",
            who.organization_name,
            crate::orkestia::access::short_id(&who.organization)
        )
    };
    let server = format!(
        "{} · {}",
        client::host_of(&report.conn.url).unwrap_or(&report.conn.url),
        if who.server.is_empty() {
            "MCP"
        } else {
            &who.server
        }
    );
    let rows = vec![
        kit::kv_row(&glyphs::USER, "Signed in as", &who.user, p),
        kit::kv_row(&glyphs::HASH, "Organization", &org, p),
        kit::kv_row(
            &glyphs::LAYERS,
            "Can see",
            &format!("{} in {}", count_words(report.secrets), report.conn.mount),
            p,
        ),
        kit::kv_row(&glyphs::GLOBE, "Server", &server, p),
    ];
    col()
        .key("orkestia-report")
        .w_full()
        .gap(8.0)
        .child(callout(
            "orkestia-report-title",
            &glyphs::SHIELD,
            p.success,
            p.success_soft,
            if report.conn.is_tls() {
                "Connection works · TLS verified"
            } else {
                "Connection works · local test server"
            },
            None,
            p,
        ))
        .child(kit::group("orkestia-report-rows", rows, p))
}
