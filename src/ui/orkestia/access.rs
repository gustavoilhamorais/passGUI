//! Who may use a secret: the "Allow use" form and its review, and the confirmations for taking
//! access away and for deleting.

use super::{
    busy_button, callout, caption, chip, dialog_footer, error_callout, field_title, line_field,
    section,
};
use crate::app_state::{AppState, ModalState};
use crate::orkestia::SecretDetail;
use crate::orkestia::access::{METHODS, ORIGINS, PrincipalKind, Rule, known_principals};
use crate::orkestia::state::{AccessForm, Confirm, ConfirmDialog, OrkestiaDialog, Workflows};
use crate::orkestia::workflows::{self, Choice, SavedWorkflow, Source};
use crate::ui::glyphs;
use crate::ui::kit::{self, RADIUS, Tone};
use crate::ui::modals::shell;
use crate::ui::theme::{Palette, font};
use rune::{Color, Cursor, El, TextEdit, col, el, icon, row, text};

/// The dialog's form, while it's up.
fn form(s: &mut AppState) -> Option<&mut AccessForm> {
    match &mut s.modal {
        Some(ModalState::Orkestia(d)) => match d.as_mut() {
            OrkestiaDialog::Access(f) => Some(f),
            _ => None,
        },
        _ => None,
    }
}

/// The window width from which the form sits in two columns, so all of it is on screen.
const TWO_COLUMNS: f32 = 930.0;

pub(super) fn dialog(s: &AppState, form: &AccessForm, p: Palette, window_w: f32) -> El {
    let columns = !form.review && window_w >= TWO_COLUMNS;
    let (body, footer) = if form.review {
        review(form, s.orkestia.workflows.list(), p)
    } else {
        fields(s, form, columns, p)
    };
    shell(
        "orkestia-access",
        &glyphs::SHIELD,
        p.accent_fg,
        p.accent_soft,
        if form.review {
            "Review the change"
        } else {
            "Allow use"
        },
        Some(&form.path),
        if columns { 880.0 } else { 580.0 },
        None,
        body,
        footer,
        p,
    )
}

fn cancel(p: Palette) -> El {
    kit::button("orkestia-access-cancel", "Cancel", None, Tone::Ghost, p)
        .on_press(|s: &mut AppState| s.modal = None)
}

fn fields(s: &AppState, f: &AccessForm, columns: bool, p: Palette) -> (El, El) {
    let kinds = PrincipalKind::ALL
        .into_iter()
        .map(|kind| {
            kit::segment(
                format!("orkestia-kind-{}", kind.wire()),
                kind.label(),
                None,
                f.kind == kind,
                p,
            )
            .preserve_focus_on_press(true)
            .on_press(move |s: &mut AppState| {
                if let Some(f) = form(s) {
                    f.kind = kind;
                }
            })
        })
        .collect();
    let (label, placeholder) = match f.kind {
        PrincipalKind::Role => ("Role", "admin"),
        PrincipalKind::Member => ("Member ID", "The member's id, not their e-mail"),
        PrincipalKind::Agent => ("Agent ID", "The agent's id"),
        PrincipalKind::ApiToken => ("API token ID", "The token's id"),
    };
    let mut who = col()
        .w_full()
        .gap(6.0)
        .child(field_title("Who", p))
        .child(kit::segmented(kinds, p))
        .child(line_field(
            label,
            "orkestia-reference",
            &f.reference,
            placeholder,
            None,
            p,
            dialog_field!(Access, reference),
        ));
    // Ids are hard to come by: offer the ones this secret's history names.
    let secret = s.orkestia.secret.as_deref().filter(|d| d.path == f.path);
    if let Some(secret) = secret {
        let known = known_principals(secret, s.orkestia.activity.events());
        if f.kind != PrincipalKind::Role {
            let mut chips = col().w_full().gap(4.0);
            let mut any = false;
            for (i, k) in known
                .iter()
                .filter(|k| k.kind == f.kind)
                .take(3)
                .enumerate()
            {
                any = true;
                let reference = k.reference.clone();
                let words = format!(
                    "{} · {}",
                    crate::orkestia::access::short_id(&k.reference),
                    k.seen
                );
                chips = chips.child(
                    chip(
                        format!("orkestia-known-{i}"),
                        &words,
                        f.reference.text == k.reference,
                        p,
                    )
                    .justify_start()
                    .on_press(move |s: &mut AppState| {
                        if let Some(f) = form(s) {
                            f.reference = TextEdit::new(&reference);
                        }
                    }),
                );
            }
            if any {
                who = who.child(chips);
            }
        }
    }

    let origins = ORIGINS.iter().enumerate().fold(
        row().w_full().gap(6.0).flex_wrap(),
        |r, (i, (wire, words))| {
            r.child(
                chip(format!("orkestia-origin-{wire}"), words, f.origins[i], p).on_press(
                    move |s: &mut AppState| {
                        if let Some(f) = form(s) {
                            f.origins[i] = !f.origins[i];
                        }
                    },
                ),
            )
        },
    );
    let methods =
        METHODS
            .iter()
            .enumerate()
            .fold(row().w_full().gap(6.0).flex_wrap(), |r, (i, method)| {
                r.child(
                    chip(format!("orkestia-method-{method}"), method, f.methods[i], p).on_press(
                        move |s: &mut AppState| {
                            if let Some(f) = form(s) {
                                f.methods[i] = !f.methods[i];
                            }
                        },
                    ),
                )
            });

    let release = row()
        .w_full()
        .gap(12.0)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text("Hand the value to the workflow")
                        .font(font::LABEL)
                        .color(p.text),
                )
                .child(caption(
                    if f.release {
                        "The workflow can read the value."
                    } else {
                        "Off: the vault uses it on the workflow's behalf and never reveals it."
                    },
                    p,
                )),
        )
        .child(
            kit::switch(
                "orkestia-release",
                f.release,
                "Hand the value to the workflow",
                p,
            )
            .preserve_focus_on_press(true)
            .on_press(|s: &mut AppState| {
                if let Some(f) = form(s) {
                    f.release = !f.release;
                }
            }),
        );

    let mut conditions = col()
        .w_full()
        .gap(12.0)
        .child(
            col()
                .w_full()
                .gap(6.0)
                .child(field_title("Runs started by", p))
                .child(origins),
        )
        .child(release)
        .child(el().w_full().h(1.0).fill(p.divider))
        .child(section("Where it can be sent over HTTP", p))
        .child(
            col()
                .w_full()
                .gap(6.0)
                .child(line_field(
                    "Hosts",
                    "orkestia-hosts",
                    &f.hosts,
                    "api.example.org",
                    Some(&glyphs::GLOBE),
                    p,
                    dialog_field!(Access, hosts),
                ))
                .child(caption(
                    "Only these hosts, for every rule of this secret. Empty: the vault sends it \
                     nowhere.",
                    p,
                )),
        )
        .child(
            col()
                .w_full()
                .gap(6.0)
                .child(field_title("Methods", p))
                .child(methods),
        );
    conditions = if f.header_editable {
        conditions.child(
            row()
                .w_full()
                .gap(10.0)
                .child(
                    line_field(
                        "Header",
                        "orkestia-header",
                        &f.header,
                        "Authorization",
                        None,
                        p,
                        dialog_field!(Access, header),
                    )
                    .w(200.0),
                )
                .child(
                    line_field(
                        "Header value",
                        "orkestia-template",
                        &f.template,
                        "Bearer {value}",
                        None,
                        p,
                        dialog_field!(Access, template),
                    )
                    .grow(1.0)
                    .w(0.0)
                    .min_w(0.0),
                ),
        )
    } else {
        conditions.child(caption(
            "This secret is placed some other way than a header; that stays as it is.",
            p,
        ))
    };
    let picker = workflow_picker(s, f, p);
    let body = if columns {
        // The workflows get a column to themselves: it's the list that grows.
        row()
            .w_full()
            .gap(24.0)
            .items_start()
            .child(
                col()
                    .grow(1.0)
                    .w(0.0)
                    .min_w(0.0)
                    .gap(12.0)
                    .child(who)
                    .child(conditions),
            )
            .child(picker.grow(1.0).w(0.0).min_w(0.0))
    } else {
        col()
            .w_full()
            .gap(12.0)
            .child(who)
            .child(picker)
            .child(conditions)
    };
    let footer = dialog_footer(
        f.error.as_ref().map(|e| error_callout(e, f.failures, p)),
        vec![
            cancel(p),
            kit::button(
                "orkestia-review",
                "Review change",
                Some(&glyphs::CHEVRON_RIGHT),
                Tone::Primary,
                p,
            )
            .on_press(|s: &mut AppState| s.orkestia_review()),
        ],
    );
    (body, footer)
}

/// The workflows to pick from, by name, under where they come from.
fn workflow_picker(s: &AppState, f: &AccessForm, p: Palette) -> El {
    let secret = s.orkestia.secret.as_deref().filter(|d| d.path == f.path);
    let rules = secret.map(SecretDetail::parsed_rules).unwrap_or_default();
    let activity = match secret {
        Some(_) => s.orkestia.activity.events(),
        None => &[],
    };
    let choices = workflows::choices(s.orkestia.workflows.list(), &rules, activity);
    let from = |source: Source| choices.iter().filter(move |c| c.source == source);
    let add =
        |picker: El, c: &Choice| picker.child(choice_row(c, f.workflows.contains(&c.consumer), p));

    let mut picker = col()
        .w_full()
        .gap(6.0)
        .child(field_title("Workflows that may use it", p));
    picker = from(Source::Action).fold(picker, add);

    picker = picker.child(subheading("Your saved workflows", p));
    picker = match &s.orkestia.workflows {
        Workflows::Unavailable(why) => picker.child(caption(why.clone(), p)),
        Workflows::Loaded(_) if from(Source::Saved).next().is_none() => picker.child(caption(
            "None of your saved workflows reads or sends a secret.",
            p,
        )),
        Workflows::Loaded(_) => from(Source::Saved).fold(picker, add),
        _ => picker.child(caption("Listing your saved workflows…", p)),
    };

    if from(Source::Secret).next().is_some() {
        picker = picker.child(subheading("Already on this secret", p));
        picker = from(Source::Secret).fold(picker, add);
    }
    picker
}

fn subheading(label: &str, p: Palette) -> El {
    text(label.to_owned())
        .font(font::CAPTION)
        .color(p.text_secondary)
        .mt(4.0)
}

/// One workflow to pick: its name and what it does, in short until it's picked.
fn choice_row(c: &Choice, on: bool, p: Palette) -> El {
    let about = if on {
        c.about.as_str()
    } else {
        workflows::first_sentence(&c.about)
    };
    let mut texts = col().grow(1.0).min_w(0.0).gap(2.0).child(
        text(c.name.clone())
            .font(font::BODY_STRONG)
            .color(p.text)
            .wrap(),
    );
    if !about.is_empty() {
        texts = texts.child(caption(about.to_owned(), p));
    }
    let mut mark = el()
        .size(18.0, 18.0)
        .radius(5.0)
        .center()
        .border(1.5, if on { p.accent } else { p.border });
    if on {
        mark = mark
            .fill(p.accent_soft)
            .child(icon(&glyphs::CHECK, 13.0).color(p.accent_fg));
    }
    let consumer = c.consumer.clone();
    let pick = row()
        .key(format!("orkestia-workflow-{}", c.consumer))
        .role("checkbox")
        .label(c.name.clone())
        .checked(on)
        .preserve_focus_on_press(true)
        .w_full()
        .px(12.0)
        .py(9.0)
        .gap(12.0)
        .items_start()
        .radius(RADIUS)
        .border(1.0, if on { p.accent } else { p.border_subtle })
        .cursor(Cursor::Pointer);
    let pick = if on {
        pick.fill(p.accent_soft)
    } else {
        pick.fill(Color::TRANSPARENT).hover_fill(p.ghost_hover)
    };
    pick.child(mark)
        .child(texts)
        .on_press(move |s: &mut AppState| {
            if let Some(f) = form(s) {
                f.toggle_workflow(&consumer);
            }
        })
}

/// What applying the form does, before it does it.
fn review(f: &AccessForm, saved: &[SavedWorkflow], p: Palette) -> (El, El) {
    let rows = f
        .grant()
        .review(&f.seen_rules, f.seen_usage.as_ref(), saved)
        .into_iter()
        .map(|(label, value)| kit::kv_row(review_glyph(label), label, &value, p))
        .collect();
    let others = match f.seen_rules.len() {
        0 => "This is the secret's first rule.".to_owned(),
        1 => "It adds to the secret's one rule: whoever that allows stays allowed.".to_owned(),
        n => format!("It adds to the secret's {n} rules: whoever they allow stays allowed."),
    };
    let mut body = col()
        .key("orkestia-review-rows")
        .w_full()
        .gap(12.0)
        .child(kit::group("orkestia-review-group", rows, p))
        .child(caption(others, p));
    if f.grant().release {
        body = body.child(callout(
            "orkestia-release-warning",
            &glyphs::ALERT,
            p.warning,
            p.warning_soft,
            "The workflow will be able to read the value",
            None,
            p,
        ));
    }
    let footer = dialog_footer(
        f.error.as_ref().map(|e| error_callout(e, f.failures, p)),
        vec![
            cancel(p),
            kit::button("orkestia-back", "Back", None, Tone::Secondary, p).on_press(
                |s: &mut AppState| {
                    if let Some(f) = form(s) {
                        f.review = false;
                        f.error = None;
                    }
                },
            ),
            if f.busy {
                busy_button("orkestia-apply", "Applying…", p)
            } else {
                kit::button(
                    "orkestia-apply",
                    "Apply",
                    Some(&glyphs::CHECK),
                    Tone::Primary,
                    p,
                )
                .on_press(|s: &mut AppState| s.orkestia_apply_access())
            },
        ],
    );
    (body, footer)
}

fn review_glyph(label: &str) -> &'static rune::Icon {
    match label {
        "Who" => &glyphs::USER,
        "Workflows" => &glyphs::LAYERS,
        "Runs started" => &glyphs::TIMER,
        "The value" => &glyphs::LOCK,
        _ => &glyphs::GLOBE,
    }
}

pub(super) fn confirm(c: &ConfirmDialog, saved: &[SavedWorkflow], p: Palette) -> El {
    let (title, path, text_body, button) = match &c.what {
        Confirm::Delete { path, versions } => {
            let versions = match versions {
                0 => "every version of it".to_owned(),
                1 => "its 1 version".to_owned(),
                n => format!("its {n} versions"),
            };
            (
                "Delete secret",
                path,
                format!(
                    "The secret, {versions} and its access rules are deleted from the Orkestia \
                     Vault. This can't be undone, and workflows that use it will stop finding it."
                ),
                "Delete secret",
            )
        }
        Confirm::RemoveRule {
            path,
            rule,
            seen_rules,
            ..
        } => {
            let rule = Rule::parse(rule);
            let left = if seen_rules.len() <= 1 {
                " It's the only rule: after this, nobody can use the secret."
            } else {
                " The other rules stay."
            };
            (
                "Remove access",
                path,
                format!(
                    "{} can no longer use the secret through this rule ({}).{left}",
                    rule.who(),
                    workflows::names(&rule.consumers, saved, ", ")
                ),
                "Remove rule",
            )
        }
    };
    let body = col().w_full().gap(12.0).child(
        text(text_body)
            .font(font::BODY)
            .color(p.text_secondary)
            .wrap(),
    );
    let footer = dialog_footer(
        c.error.as_ref().map(|e| error_callout(e, 1, p)),
        vec![
            kit::button("orkestia-confirm-cancel", "Cancel", None, Tone::Ghost, p)
                .on_press(|s: &mut AppState| s.modal = None),
            if c.busy {
                busy_button("orkestia-confirm", "Working…", p)
            } else {
                kit::button(
                    "orkestia-confirm",
                    button,
                    Some(&glyphs::TRASH),
                    Tone::Danger,
                    p,
                )
                .on_press(|s: &mut AppState| s.orkestia_confirm())
            },
        ],
    );
    shell(
        "orkestia-confirm-dialog",
        &glyphs::TRASH,
        p.danger,
        p.danger_soft,
        title,
        Some(path),
        460.0,
        None,
        body,
        footer,
        p,
    )
}
