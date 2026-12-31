//! A new secret, or a new version of one: the path, the value exactly as typed, a description
//! and labels. Nothing else goes into the value, since whoever uses it gets all of it.

use super::{busy_button, callout, caption, dialog_footer, error_callout, field_title, line_field};
use crate::app_state::{AppState, ModalState};
use crate::generator::generate_password;
use crate::orkestia::state::{OrkestiaDialog, SecretEditor};
use crate::ui::glyphs;
use crate::ui::kit::{self, RADIUS, RADIUS_SM, Tone};
use crate::ui::modals::shell;
use crate::ui::theme::{Palette, font};
use rune::{Cursor, El, TextEdit, col, el, icon, row, text, text_input};

pub(super) fn dialog(ed: &SecretEditor, p: Palette) -> El {
    let (title, subtitle) = match ed.base {
        None => (
            "New secret",
            "Encrypted in the Orkestia Vault; passGUI never reads it back".to_owned(),
        ),
        Some(v) => (
            "Rotate secret",
            format!("Writes version {} over version {v}", v + 1),
        ),
    };
    let mut form = col().w_full().gap(14.0);
    form = if ed.base.is_none() {
        form.child(
            col()
                .w_full()
                .gap(6.0)
                .child(line_field(
                    "Path",
                    "orkestia-path",
                    &ed.path,
                    "folder/name, like team/ops/api-token",
                    None,
                    p,
                    dialog_field!(Editor, path),
                ))
                .child(caption("Folders come from the slashes.", p)),
        )
    } else {
        form.child(kit::group(
            "orkestia-editor-path",
            vec![kit::kv_row(&glyphs::FOLDER, "Path", &ed.path.text, p)],
            p,
        ))
    };
    form = form
        .child(value_field(ed, p))
        .child(line_field(
            "Description",
            "orkestia-description",
            &ed.description,
            "What it's for",
            None,
            p,
            dialog_field!(Editor, description),
        ))
        .child(
            col()
                .w_full()
                .gap(6.0)
                .child(field_title("Labels", p))
                .child(
                    el().w_full()
                        .h(56.0)
                        .px(11.0)
                        .py(8.0)
                        .radius(RADIUS)
                        .fill(p.input_bg)
                        .border(1.0, p.border)
                        .hover_border(p.text_faint)
                        .focus_within_ring(1.5, 0.0, p.accent)
                        .cursor(Cursor::Text)
                        .child(
                            text_input(&ed.labels, font::MONO_SMALL)
                                .key("orkestia-labels")
                                .label("Labels")
                                .placeholder("owner: platform-team", p.text_faint)
                                .color(p.text)
                                .caret_color(p.accent)
                                .selection_color(p.accent_soft)
                                .no_focus_ring()
                                .w_full()
                                .h_full()
                                .on_edit(dialog_field!(Editor, labels)),
                        ),
                )
                .child(caption(
                    "One key: value per line. Labels and the description aren't encrypted: keep \
                     secrets out of them.",
                    p,
                )),
        );
    if ed.base.is_none() {
        form = form.child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(icon(&glyphs::SHIELD, 14.0).color(p.text_muted))
                .child(
                    caption("Nobody can use a new secret until you allow it.", p)
                        .grow(1.0)
                        .min_w(0.0),
                ),
        );
    }
    let message = if let Some(err) = &ed.error {
        Some(error_callout(err, ed.failures, p))
    } else {
        ed.notice.as_ref().map(|notice| {
            callout(
                "orkestia-editor-notice",
                &glyphs::ALERT,
                p.warning,
                p.warning_soft,
                "Not saved",
                Some(notice.clone()),
                p,
            )
        })
    };

    let save = match ed.base {
        None => "Create secret".to_owned(),
        Some(v) => format!("Save version {}", v + 1),
    };
    let footer = dialog_footer(
        message,
        vec![
            kit::button("orkestia-editor-cancel", "Cancel", None, Tone::Ghost, p)
                .on_press(|s: &mut AppState| s.modal = None),
            if ed.busy {
                busy_button("orkestia-save", "Saving…", p)
            } else {
                kit::button(
                    "orkestia-save",
                    &save,
                    Some(&glyphs::CHECK),
                    Tone::Primary,
                    p,
                )
                .on_press(|s: &mut AppState| s.orkestia_save_secret())
            },
        ],
    );
    shell(
        "orkestia-editor",
        &glyphs::VAULT,
        p.accent_fg,
        p.accent_soft,
        title,
        Some(&subtitle),
        540.0,
        None,
        form,
        footer,
        p,
    )
}

/// The value: hidden unless revealed, several lines, with "Generate".
fn value_field(ed: &SecretEditor, p: Palette) -> El {
    let small = |key: &'static str, glyph, label: &str| {
        row()
            .key(key)
            .role("button")
            .label(label.to_owned())
            .h(24.0)
            .px(8.0)
            .gap(5.0)
            .center()
            .radius(RADIUS_SM)
            .fill(p.accent_soft)
            .hover_fill(p.card_selected)
            .cursor(Cursor::Pointer)
            .preserve_focus_on_press(true)
            .child(icon(glyph, 13.0).color(p.accent_fg))
    };
    let generate = small("orkestia-generate", &glyphs::DICE, "Generate a value")
        .child(text("Generate").font(font::LABEL).color(p.accent_fg))
        .on_press(|s: &mut AppState| {
            let value = generate_password(&s.config.password_defaults);
            if let Some(ModalState::Orkestia(d)) = &mut s.modal
                && let OrkestiaDialog::Editor(ed) = d.as_mut()
            {
                ed.value = TextEdit::new(value.as_str()).secure();
            }
        });
    let (eye, eye_label) = if ed.shown {
        (&glyphs::EYE_OFF, "Hide the value")
    } else {
        (&glyphs::EYE, "Show the value")
    };
    let reveal = small("orkestia-show-value", eye, eye_label).on_press(|s: &mut AppState| {
        if let Some(ModalState::Orkestia(d)) = &mut s.modal
            && let OrkestiaDialog::Editor(ed) = d.as_mut()
        {
            ed.shown = !ed.shown;
        }
    });
    let mut field = col()
        .w_full()
        .gap(6.0)
        .child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .child(field_title("Value", p).grow(1.0))
                .child(generate)
                .child(reveal),
        )
        .child(
            el().w_full()
                .h(80.0)
                .px(11.0)
                .py(9.0)
                .radius(RADIUS)
                .fill(p.input_bg)
                .border(1.0, p.border)
                .hover_border(p.text_faint)
                .focus_within_ring(1.5, 0.0, p.accent)
                .cursor(Cursor::Text)
                .child(
                    text_input(&ed.value, font::MONO_SMALL)
                        .key("orkestia-value")
                        .label("Value")
                        .placeholder("Paste it, type it or generate one", p.text_faint)
                        .revealed(ed.shown)
                        .color(p.text)
                        .caret_color(p.accent)
                        .selection_color(p.accent_soft)
                        .no_focus_ring()
                        .w_full()
                        .h_full()
                        .on_edit(dialog_field!(Editor, value)),
                ),
        );
    if ed.stray_whitespace() {
        field = field.child(
            caption(
                "It starts or ends with a space or a line break, and is saved exactly like that.",
                p,
            )
            .key("orkestia-whitespace")
            .color(p.warning),
        );
    }
    field
}
