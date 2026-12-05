//! passGUI's UI kit: the handful of controls every pane is built from, all drawn from the
//! active [`Palette`]. Builders return plain [`El`]s; callers attach `on_press` / `on_press_tx`.

use crate::app_state::AppState;
use crate::generator::StrengthLevel;
use crate::ui::glyphs;
use crate::ui::theme::{Palette, font};
use rune::tok::TextStyle;
use rune::{Color, Cursor, El, Icon, TextEdit, col, el, icon, row, text, text_input};

pub const RADIUS_SM: f32 = 6.0;
pub const RADIUS: f32 = 8.0;
pub const RADIUS_LG: f32 = 12.0;
pub const RADIUS_XL: f32 = 16.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// Brass fill: the one main action of a surface.
    Primary,
    /// Neutral filled control with a hairline border.
    Secondary,
    /// Transparent until hovered.
    Ghost,
    /// Destructive.
    Danger,
}

/// A text button, optionally led by an icon.
pub fn button(
    key: impl Into<String>,
    label: &str,
    glyph: Option<&'static Icon>,
    tone: Tone,
    p: Palette,
) -> El {
    let (fill, hover, fg) = match tone {
        Tone::Primary => (p.accent, p.accent_hover, p.accent_text),
        Tone::Secondary => (p.control, p.control_hover, p.text),
        Tone::Ghost => (Color::TRANSPARENT, p.ghost_hover, p.text_secondary),
        Tone::Danger => (p.danger_soft, p.danger_soft_hover, p.danger),
    };
    let mut b = row()
        .key(key)
        .role("button")
        .label(label.to_owned())
        .h(32.0)
        .pl(if glyph.is_some() { 10.0 } else { 14.0 })
        .pr(14.0)
        .gap(7.0)
        .center()
        .radius(RADIUS)
        .fill(fill)
        .hover_fill(hover)
        .press_brightness(0.93)
        .cursor(Cursor::Pointer);
    if tone == Tone::Secondary {
        b = b
            .border(1.0, p.border)
            .shadow(1.0, 2.0, p.shadow.alpha(0.12));
    }
    if tone == Tone::Primary {
        b = b.shadow(1.0, 3.0, p.shadow.alpha(0.25));
    }
    if let Some(g) = glyph {
        b = b.child(icon(g, 16.0).color(fg));
    }
    b.child(text(label.to_owned()).font(font::LABEL).color(fg))
}

/// A square icon-only button with a tooltip; `label` is its accessible name and tooltip.
pub fn icon_button(key: impl Into<String>, glyph: &'static Icon, label: &str, p: Palette) -> El {
    icon_button_sized(key, glyph, label, 30.0, p)
}

pub fn icon_button_sized(
    key: impl Into<String>,
    glyph: &'static Icon,
    label: &str,
    size: f32,
    p: Palette,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label.to_owned())
        .help(label.to_owned())
        .size(size, size)
        .center()
        .radius(RADIUS)
        .fill(Color::TRANSPARENT)
        .hover_fill(p.ghost_hover)
        .press_fill(p.ghost_press)
        .cursor(Cursor::Pointer)
        .hover_group()
        .child(
            icon(glyph, (size * 0.56).round())
                .color(p.text_muted)
                .group_color(p.text),
        )
}

/// An icon button tinted with a colour (copy actions, danger actions).
pub fn tinted_icon_button(
    key: impl Into<String>,
    glyph: &'static Icon,
    label: &str,
    fg: Color,
    bg: Color,
    bg_hover: Color,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label.to_owned())
        .help(label.to_owned())
        .size(30.0, 30.0)
        .center()
        .radius(RADIUS)
        .fill(bg)
        .hover_fill(bg_hover)
        .press_brightness(0.92)
        .cursor(Cursor::Pointer)
        .child(icon(glyph, 17.0).color(fg))
}

pub fn badge(label: &str, fg: Color, bg: Color) -> El {
    row()
        .h(20.0)
        .px(7.0)
        .center()
        .radius(RADIUS_SM)
        .fill(bg)
        .child(text(label.to_owned()).font(font::CAPTION_STRONG).color(fg))
}

/// A badge with a leading glyph.
pub fn icon_badge(glyph: &'static Icon, label: &str, fg: Color, bg: Color) -> El {
    row()
        .h(22.0)
        .pl(6.0)
        .pr(8.0)
        .gap(5.0)
        .center()
        .radius(RADIUS_SM)
        .fill(bg)
        .child(icon(glyph, 13.0).color(fg))
        .child(text(label.to_owned()).font(font::CAPTION_STRONG).color(fg))
}

/// The command modifier's key cap: "⌘" on macOS (where `Key::Command` is the Command key),
/// "Ctrl" elsewhere.
pub const MOD: &str = if cfg!(target_os = "macos") {
    "\u{2318}"
} else {
    "Ctrl"
};

/// A shortcut written out for tooltips and prose: "⌘K" on macOS, "Ctrl+K" elsewhere.
pub fn shortcut_label(key: char) -> String {
    let key = key.to_ascii_uppercase();
    if cfg!(target_os = "macos") {
        format!("{MOD}{key}")
    } else {
        format!("{MOD}+{key}")
    }
}

/// A keyboard key cap, e.g. `kbd(MOD, p)`.
pub fn kbd(label: &str, p: Palette) -> El {
    row()
        .h(20.0)
        .min_w(20.0)
        .px(6.0)
        .center()
        .radius(5.0)
        .fill(p.kbd_bg)
        .border(1.0, p.border)
        .shadow(1.0, 0.0, p.border.alpha(0.8))
        .child(
            text(label.to_owned())
                .font(font::KBD)
                .color(p.text_secondary),
        )
}

/// A shortcut made of key caps: `shortcut(&[MOD, "K"], p)`.
pub fn shortcut(keys: &[&str], p: Palette) -> El {
    let mut r = row().gap(3.0).center_y();
    for k in keys {
        r = r.child(kbd(k, p));
    }
    r
}

/// Uppercase section label.
pub fn overline(label: &str, p: Palette) -> El {
    text(label.to_uppercase())
        .font(font::OVERLINE)
        .color(p.text_faint)
}

/// A monogram tile for an entry name.
pub fn avatar(name: &str, size: f32, p: Palette) -> El {
    let initial = name
        .chars()
        .find(|c| c.is_alphanumeric())
        .unwrap_or('?')
        .to_uppercase()
        .to_string();
    let (bg, fg) = p.monogram(name);
    el().size(size, size)
        .radius((size * 0.3).round())
        .center()
        .fill(bg)
        .child(
            text(initial)
                .font(TextStyle::new((size * 0.42).round(), 600.0))
                .color(fg),
        )
}

/// An on/off switch. `label` is the accessible name.
pub fn switch(key: impl Into<String>, on: bool, label: &str, p: Palette) -> El {
    let knob =
        el().size(16.0, 16.0)
            .radius(8.0)
            .fill(Color::WHITE)
            .shadow(1.0, 3.0, p.shadow.alpha(0.35));
    let mut track = row()
        .key(key)
        .role("switch")
        .label(label.to_owned())
        .checked(on)
        .w(36.0)
        .h(20.0)
        .px(2.0)
        .center_y()
        .radius(10.0)
        .fill(if on { p.accent } else { p.switch_off })
        .hover_brightness(1.06)
        .cursor(Cursor::Pointer);
    track = if on {
        track.justify_end()
    } else {
        track.justify_start()
    };
    track.child(knob)
}

/// One segment of a segmented control. Wrap segments in [`segmented`].
pub fn segment(
    key: impl Into<String>,
    label: &str,
    glyph: Option<&'static Icon>,
    active: bool,
    p: Palette,
) -> El {
    let fg = if active { p.text } else { p.text_muted };
    let mut s = row()
        .key(key)
        .role("tab")
        .label(label.to_owned())
        .checked(active)
        .grow(1.0)
        .h(28.0)
        .px(10.0)
        .gap(6.0)
        .center()
        .radius(RADIUS_SM)
        .cursor(Cursor::Pointer);
    s = if active {
        s.fill(p.modal_bg_raised())
            .shadow(1.0, 3.0, p.shadow.alpha(0.3))
            .border(1.0, p.border_subtle)
    } else {
        s.fill(Color::TRANSPARENT).hover_fill(p.ghost_hover)
    };
    if let Some(g) = glyph {
        s = s.child(icon(g, 15.0).color(fg));
    }
    s.child(text(label.to_owned()).font(font::LABEL).color(fg))
}

pub fn segmented(segments: Vec<El>, p: Palette) -> El {
    let mut track = row()
        .w_full()
        .padding(3.0)
        .gap(3.0)
        .radius(RADIUS)
        .fill(p.input_bg)
        .border(1.0, p.border_subtle);
    for s in segments {
        track = track.child(s);
    }
    track
}

/// A labelled single-line field.
pub fn field(
    label: &str,
    key: &'static str,
    edit: &TextEdit,
    placeholder: &str,
    p: Palette,
    accessor: fn(&mut AppState) -> &mut TextEdit,
) -> El {
    col()
        .w_full()
        .gap(6.0)
        .child(
            text(label.to_owned())
                .font(font::LABEL)
                .color(p.text_secondary),
        )
        .child(input(key, label, edit, placeholder, None, p, accessor))
}

/// A bordered text input, optionally led by an icon.
pub fn input(
    key: &'static str,
    label: &str,
    edit: &TextEdit,
    placeholder: &str,
    glyph: Option<&'static Icon>,
    p: Palette,
    accessor: fn(&mut AppState) -> &mut TextEdit,
) -> El {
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
        .cursor(Cursor::Text);
    if let Some(g) = glyph {
        b = b.child(icon(g, 16.0).color(p.text_muted));
    }
    b.child(
        text_input(edit, font::BODY)
            .key(key)
            .label(label.to_owned())
            .placeholder(placeholder.to_owned(), p.text_faint)
            .color(p.text)
            .caret_color(p.accent)
            .selection_color(p.accent_soft)
            .no_focus_ring()
            .grow(1.0)
            .on_edit(accessor),
    )
}

/// A masked, one-line passphrase field led by a key glyph; Return calls `submit`. `wrong` tints
/// it after a rejected passphrase.
#[allow(clippy::too_many_arguments)]
pub fn passphrase_input(
    key: &'static str,
    label: &str,
    edit: &TextEdit,
    placeholder: &str,
    wrong: bool,
    p: Palette,
    accessor: fn(&mut AppState) -> &mut TextEdit,
    submit: fn(&mut AppState),
) -> El {
    let (border, hover, glyph_fg, ring) = if wrong {
        (p.danger, p.danger, p.danger, p.danger)
    } else {
        (p.border, p.text_faint, p.text_muted, p.accent)
    };
    row()
        .w_full()
        .h(36.0)
        .px(11.0)
        .gap(8.0)
        .center_y()
        .radius(RADIUS)
        .fill(p.input_bg)
        .border(1.0, border)
        .hover_border(hover)
        .focus_within_ring(1.5, 0.0, ring)
        .cursor(Cursor::Text)
        .child(icon(&glyphs::KEY, 16.0).color(glyph_fg))
        .child(
            text_input(edit, font::BODY)
                .key(key)
                .label(label.to_owned())
                .placeholder(placeholder.to_owned(), p.text_faint)
                .single_line()
                .secure()
                .color(p.text)
                .caret_color(p.accent)
                .selection_color(p.accent_soft)
                .no_focus_ring()
                .grow(1.0)
                .on_edit(accessor)
                .on_submit(move |s: &mut AppState, _tx| submit(s)),
        )
}

/// A grouped card whose rows are separated by hairlines.
pub fn group(key: impl Into<String>, rows: Vec<El>, p: Palette) -> El {
    let mut c = col()
        .key(key)
        .w_full()
        .radius(RADIUS_LG)
        .fill(p.card)
        .border(1.0, p.border_subtle)
        .shadow(1.0, 2.0, p.shadow.alpha(0.10));
    let n = rows.len();
    for (i, r) in rows.into_iter().enumerate() {
        c = c.child(r);
        if i + 1 < n {
            c = c.child(
                row()
                    .w_full()
                    .pl(48.0)
                    .child(el().grow(1.0).h(1.0).fill(p.divider)),
            );
        }
    }
    c
}

/// One row of a [`group`]: leading glyph, caption label over a value, trailing actions.
pub fn field_row(
    glyph: &'static Icon,
    label: El,
    value: El,
    actions: Option<El>,
    p: Palette,
) -> El {
    let mut r = row()
        .w_full()
        .min_h(58.0)
        .pl(16.0)
        .pr(12.0)
        .py(10.0)
        .gap(14.0)
        .center_y()
        .child(icon(glyph, 18.0).color(p.text_muted))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(label)
                .child(value),
        );
    if let Some(a) = actions {
        r = r.child(a);
    }
    r
}

/// The small caption above a field's value.
pub fn field_label(label: &str, p: Palette) -> El {
    text(label.to_owned())
        .font(font::CAPTION)
        .color(p.text_muted)
}

/// A muted key / value line inside a [`group`] row.
pub fn kv_row(glyph: &'static Icon, k: &str, v: &str, p: Palette) -> El {
    field_row(
        glyph,
        field_label(k, p),
        text(v.to_owned()).font(font::BODY).color(p.text).wrap(),
        None,
        p,
    )
}

impl Palette {
    /// Fill of the raised (active) segment of a segmented control.
    pub fn modal_bg_raised(&self) -> Color {
        if self.dark {
            self.control_hover
        } else {
            self.card
        }
    }
}

pub fn strength_color(level: StrengthLevel, p: Palette) -> Color {
    match level {
        StrengthLevel::Weak => p.danger,
        StrengthLevel::Fair => p.warning,
        StrengthLevel::Strong | StrengthLevel::Excellent => p.success,
    }
}

/// A four-segment strength meter, `height` points tall; size its width at the call site.
pub fn strength_meter(level: StrengthLevel, height: f32, p: Palette) -> El {
    let filled = match level {
        StrengthLevel::Weak => 1,
        StrengthLevel::Fair => 2,
        StrengthLevel::Strong => 3,
        StrengthLevel::Excellent => 4,
    };
    let on = strength_color(level, p);
    let mut r = row().gap(3.0).h(height);
    for i in 0..4 {
        r = r.child(
            el().grow(1.0)
                .h(height)
                .radius(height / 2.0)
                .fill(if i < filled { on } else { p.switch_off }),
        );
    }
    r
}
