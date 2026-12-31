//! What the vault says of the selected secret: who may use it, where it may be sent, what has
//! happened to it and its versions. There's no value here: the vault never gives one back.

use super::{callout, caption, orkestia_mark, section};
use crate::app_state::AppState;
use crate::orkestia::SecretDetail;
use crate::orkestia::access::{Usage, actor_words, operation_words, principal_words, reason_words};
use crate::orkestia::client::{AuditEvent, VersionInfo, short_time};
use crate::orkestia::state::Activity;
use crate::orkestia::workflows::{self, SavedWorkflow};
use crate::ui::Layout;
use crate::ui::detail_pane::{CONTENT_MAX_W, back_button, centered_state, with_back};
use crate::ui::glyphs;
use crate::ui::kit::{self, RADIUS_LG, Tone};
use crate::ui::theme::{Palette, font};
use rune::{Align, El, ScrollSpec, col, el, icon, row, text};

pub fn detail_pane(s: &AppState, p: Palette, layout: Layout) -> El {
    let Some(path) = &s.orkestia.selected else {
        return empty_hero(p);
    };
    let narrow = layout == Layout::Narrow;
    let Some(secret) = s.orkestia.secret.as_deref().filter(|d| d.path == *path) else {
        return with_back(
            narrow,
            p,
            centered_state(
                "detail-loading",
                &glyphs::VAULT,
                p.accent_fg,
                "Opening…",
                &format!("Asking the Orkestia Vault about {path}"),
                None,
                p,
            ),
        );
    };

    let mut body = col()
        .key("detail-body")
        .w_full()
        .max_w(CONTENT_MAX_W)
        .gap(10.0);
    if let Some(about) = about(secret, p) {
        body = body.child(about);
    }
    let saved = s.orkestia.workflows.list();
    body = body.child(section("Who can use it", p));
    body = rules(body, secret, saved, p);
    body = body
        .child(section("Where it can be sent", p))
        .child(destinations(secret.binding(), p))
        .child(section("Activity", p))
        .child(activity(&s.orkestia.activity, saved, p));
    if !secret.versions.is_empty() {
        let rows = secret
            .versions
            .iter()
            .rev()
            .take(6)
            .map(|v| version_row(v, secret.version, p))
            .collect();
        let title = format!(
            "Versions · {} of {} kept",
            secret.live_versions(),
            secret.max_versions.max(secret.versions.len() as u64)
        );
        body = body
            .child(section(&title, p))
            .child(kit::group("orkestia-versions", rows, p));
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
        .child(toolbar(secret, narrow, p))
        .child(
            col()
                .key("detail-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .pr(8.0)
                .pb(24.0)
                .scroll(ScrollSpec::default())
                .child(hero(secret, p))
                .child(body),
        )
}

fn toolbar(secret: &SecretDetail, narrow: bool, p: Palette) -> El {
    let folder = secret.path.rsplit_once('/').map_or("", |(f, _)| f);
    let crumbs = if folder.is_empty() {
        "Orkestia Vault".to_owned()
    } else {
        format!(
            "Orkestia Vault / {}",
            folder.split('/').collect::<Vec<_>>().join(" / ")
        )
    };
    let mut bar = row()
        .key("detail-header")
        .w_full()
        .max_w(CONTENT_MAX_W)
        .h(52.0)
        .gap(6.0)
        .center_y();
    if narrow {
        bar = bar.child(back_button(p)).child(el().w(2.0));
    }
    let path = secret.path.clone();
    bar.child(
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
            "orkestia-copy-path",
            "Copy path",
            Some(&glyphs::COPY),
            Tone::Secondary,
            p,
        )
        .h(30.0)
        .help("The path is how workflows and agents name it")
        .on_press_tx(move |s: &mut AppState, tx| {
            s.touch();
            tx.copy(&path);
            s.set_toast("Copied the path", false);
        }),
    )
    .child(
        kit::button(
            "orkestia-rotate",
            "Rotate",
            Some(&glyphs::REFRESH),
            Tone::Secondary,
            p,
        )
        .h(30.0)
        .help("Write a new version of the value")
        .on_press(|s: &mut AppState| s.orkestia_rotate()),
    )
    .child(el().w(1.0).h(18.0).ml(2.0).mr(2.0).fill(p.divider))
    .child(
        kit::tinted_icon_button(
            "orkestia-delete",
            &glyphs::TRASH,
            "Delete secret",
            p.danger,
            rune::Color::TRANSPARENT,
            p.danger_soft,
        )
        .on_press(|s: &mut AppState| s.orkestia_ask_delete()),
    )
}

fn hero(secret: &SecretDetail, p: Palette) -> El {
    let title = secret
        .path
        .rsplit_once('/')
        .map_or(secret.path.as_str(), |(_, n)| n);
    row()
        .key("detail-hero")
        .w_full()
        .pt(8.0)
        .pb(20.0)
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
                        .wrap(),
                )
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(kit::icon_badge(
                            &glyphs::LOCK,
                            "Sealed",
                            p.accent_fg,
                            p.accent_soft,
                        ))
                        .child(kit::badge(
                            &format!("v{}", secret.version),
                            p.text_secondary,
                            p.control,
                        ))
                        .child(
                            text(secret.path.clone())
                                .font(font::CAPTION)
                                .color(p.text_faint)
                                .grow(1.0)
                                .min_w(0.0)
                                .wrap(),
                        ),
                ),
        )
}

/// Description, labels and the last write.
fn about(secret: &SecretDetail, p: Palette) -> Option<El> {
    let mut rows = Vec::new();
    if !secret.description.is_empty() {
        rows.push(kit::kv_row(
            &glyphs::NOTE,
            "Description",
            &secret.description,
            p,
        ));
    }
    if !secret.labels.is_empty() {
        let labels: Vec<String> = secret
            .labels
            .iter()
            .map(|(k, v)| format!("{k}: {v}"))
            .collect();
        rows.push(kit::kv_row(&glyphs::HASH, "Labels", &labels.join("\n"), p));
    }
    if let Some(v) = secret.current().filter(|v| !v.created_by.is_empty()) {
        rows.push(kit::kv_row(
            &glyphs::USER,
            "Last written",
            &format!(
                "{} · {}",
                actor_words(&v.created_by),
                short_time(&v.created_at)
            ),
            p,
        ));
    }
    (!rows.is_empty()).then(|| kit::group("orkestia-about", rows, p))
}

/// The access rules, or the warning that there are none.
fn rules(body: El, secret: &SecretDetail, saved: &[SavedWorkflow], p: Palette) -> El {
    let allow = |tone| {
        kit::button(
            "orkestia-allow-use",
            "Allow use",
            Some(&glyphs::PLUS),
            tone,
            p,
        )
        .on_press(|s: &mut AppState| s.orkestia_allow_use())
    };
    if secret.rules.is_empty() {
        return body.child(
            callout(
                "orkestia-nobody",
                &glyphs::ALERT,
                p.warning,
                p.warning_soft,
                "Nobody can use this yet",
                Some(
                    "The vault refuses every workflow and agent until a rule allows it.".to_owned(),
                ),
                p,
            )
            .child(allow(Tone::Primary)),
        );
    }
    let rows = secret
        .parsed_rules()
        .into_iter()
        .enumerate()
        .map(|(i, rule)| {
            let texts = col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(rule.who())
                        .font(font::BODY_STRONG)
                        .color(p.text)
                        .wrap(),
                )
                .child(
                    text(rule.through(saved))
                        .font(font::BODY)
                        .color(p.text_secondary)
                        .wrap(),
                )
                .child(caption(rule.conditions(), p));
            row()
                .key(format!("orkestia-rule-{i}"))
                .w_full()
                .min_h(58.0)
                .pl(16.0)
                .pr(12.0)
                .py(10.0)
                .gap(14.0)
                .center_y()
                .child(icon(&glyphs::SHIELD, 18.0).color(if rule.releases() {
                    p.warning
                } else {
                    p.success
                }))
                .child(texts)
                .child(
                    kit::icon_button_sized(
                        format!("orkestia-remove-rule-{i}"),
                        &glyphs::CLOSE,
                        &format!("Remove the rule for {}", rule.who()),
                        28.0,
                        p,
                    )
                    .on_press(move |s: &mut AppState| s.orkestia_ask_remove_rule(i)),
                )
        })
        .collect();
    body.child(kit::group("orkestia-rules", rows, p))
        .child(row().w_full().child(allow(Tone::Secondary)))
}

/// The hosts, methods and header `vault.http.request` follows.
fn destinations(binding: Option<Usage>, p: Palette) -> El {
    let rows = match binding {
        None => vec![kit::kv_row(
            &glyphs::GLOBE,
            "Nowhere yet",
            "The vault won't send it in HTTP calls. \"Allow use\" sets the hosts.",
            p,
        )],
        Some(u) => vec![
            kit::kv_row(
                &glyphs::GLOBE,
                "Only to",
                &if u.hosts.is_empty() {
                    "No host".to_owned()
                } else {
                    u.hosts.join(", ")
                },
                p,
            ),
            kit::kv_row(
                &glyphs::LAYERS,
                "Methods",
                &if u.methods.is_empty() {
                    "GET".to_owned()
                } else {
                    u.methods.join(", ")
                },
                p,
            ),
            kit::kv_row(&glyphs::KEY, "Sent as", &u.placement_words(), p),
        ],
    };
    kit::group("orkestia-destinations", rows, p)
}

/// A muted line in a card of its own.
fn note(key: &'static str, body: &str, p: Palette) -> El {
    row()
        .key(key)
        .w_full()
        .px(16.0)
        .py(14.0)
        .radius(RADIUS_LG)
        .fill(p.card)
        .border(1.0, p.border_subtle)
        .child(caption(body, p).grow(1.0).min_w(0.0))
}

fn activity(activity: &Activity, saved: &[SavedWorkflow], p: Palette) -> El {
    match activity {
        Activity::Loading => note("orkestia-activity-loading", "Reading the audit log…", p),
        Activity::Unavailable(why) => note("orkestia-activity-unavailable", why, p),
        Activity::Events(events) if events.is_empty() => {
            note("orkestia-activity-empty", "Nothing recorded yet.", p)
        }
        Activity::Events(events) => kit::group(
            "orkestia-activity",
            events
                .iter()
                .enumerate()
                .map(|(i, e)| event_row(i, e, saved, p))
                .collect(),
            p,
        ),
    }
}

fn headline(e: &AuditEvent) -> String {
    let who = principal_words(&e.principal_kind, &e.principal_ref);
    let what = operation_words(&e.operation);
    match e.outcome.as_str() {
        "denied" => format!("Refused to {who}"),
        "error" => format!("{what} failed for {who}"),
        _ => format!("{what} by {who}"),
    }
}

fn event_row(i: usize, e: &AuditEvent, saved: &[SavedWorkflow], p: Palette) -> El {
    let (glyph, color) = match e.outcome.as_str() {
        "denied" => (&glyphs::ALERT, p.danger),
        "error" => (&glyphs::ALERT, p.warning),
        _ => (&glyphs::CHECK, p.success),
    };
    let mut details = Vec::new();
    let reason = reason_words(&e.reason);
    if !reason.is_empty() {
        details.push(reason);
    }
    // The vault's own runs change the secret: the headline already says how.
    if !e.workflow_type.is_empty() && !e.workflow_type.starts_with("vault.secret.") {
        details.push(workflows::name_of(&e.workflow_type, saved));
    }
    if let Some(v) = e.version {
        details.push(format!("v{v}"));
    }
    let mut texts = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(2.0)
        .child(text(headline(e)).font(font::BODY).color(p.text).wrap());
    if !details.is_empty() {
        texts = texts.child(caption(details.join(" · "), p));
    }
    row()
        .key(format!("orkestia-event-{i}"))
        .w_full()
        .min_h(46.0)
        .pl(16.0)
        .pr(12.0)
        .py(8.0)
        .gap(14.0)
        .center_y()
        .child(icon(glyph, 16.0).color(color))
        .child(texts)
        .child(
            text(short_time(&e.at))
                .font(font::COUNT)
                .color(p.text_faint),
        )
}

fn version_row(v: &VersionInfo, current: u64, p: Palette) -> El {
    let (fg, bg, label) = match v.state.as_str() {
        "active" if v.version == current => (p.success, p.success_soft, "current"),
        "active" => (p.text_secondary, p.control, "kept"),
        "deleted" => (p.warning, p.warning_soft, "deleted"),
        "destroyed" => (p.danger, p.danger_soft, "destroyed"),
        other => (p.text_secondary, p.control, other),
    };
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
                .child(
                    text(short_time(&v.created_at))
                        .font(font::BODY)
                        .color(p.text)
                        .wrap(),
                )
                .child(
                    text(actor_words(&v.created_by))
                        .font(font::CAPTION)
                        .color(p.text_muted)
                        .wrap(),
                ),
        )
        .child(kit::badge(label, fg, bg))
}

fn empty_hero(p: Palette) -> El {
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
        .child(orkestia_mark(76.0, p).radius(19.0))
        .child(el().h(4.0))
        .child(text("Nothing selected").font(font::DISPLAY).color(p.text))
        .child(
            text(
                "Pick a secret to see who can use it, where it can be sent and what has happened \
                 to it. Values are sealed: passGUI writes them and never reads one back.",
            )
            .font(font::BODY)
            .color(p.text_muted)
            .wrap()
            .align(Align::Center)
            .max_w(360.0),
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
                .child(hint(&[kit::MOD, "N"], "New secret"))
                .child(hint(&[kit::MOD, "R"], "Refresh")),
        )
}
