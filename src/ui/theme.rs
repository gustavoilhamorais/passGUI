//! passGUI's visual language: "brass on ink". Cool, low-chroma ink neutrals carry the
//! structure; a single warm brass accent (the logo's key) marks what is actionable or selected.

use rune::{Color, oklch, oklcha};

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub dark: bool,
    /// Main canvas (detail pane).
    pub bg: Color,
    pub sidebar: Color,
    pub list_bg: Color,
    /// Grouped-field cards.
    pub card: Color,
    pub card_hover: Color,
    /// Selected list / nav row.
    pub card_selected: Color,
    pub input_bg: Color,
    /// Neutral filled controls (secondary buttons, segmented tracks).
    pub control: Color,
    pub control_hover: Color,
    /// Transparent-at-rest controls (icon buttons, nav rows) on hover / press.
    pub ghost_hover: Color,
    pub ghost_press: Color,
    pub border: Color,
    pub border_subtle: Color,
    pub divider: Color,
    pub text: Color,
    pub text_secondary: Color,
    pub text_muted: Color,
    pub text_faint: Color,
    /// Brass fill for primary actions.
    pub accent: Color,
    pub accent_hover: Color,
    pub accent_soft: Color,
    /// Brass used as text or icon colour on neutral surfaces (darker in light mode for contrast).
    pub accent_fg: Color,
    /// Text and icons drawn on an `accent` fill.
    pub accent_text: Color,
    pub success: Color,
    pub success_soft: Color,
    pub warning: Color,
    pub warning_soft: Color,
    pub danger: Color,
    pub danger_soft: Color,
    pub danger_soft_hover: Color,
    pub modal_backdrop: Color,
    pub modal_bg: Color,
    pub shadow: Color,
    pub status_bar: Color,
    pub kbd_bg: Color,
    pub switch_off: Color,
}

const INK: f32 = 264.0;

impl Palette {
    pub fn for_dark(dark: bool) -> Self {
        if dark {
            Self {
                dark,
                bg: oklch(0.175, 0.012, INK),
                sidebar: oklch(0.148, 0.012, INK),
                list_bg: oklch(0.162, 0.012, INK),
                card: oklch(0.207, 0.013, INK),
                card_hover: oklch(0.232, 0.014, INK),
                card_selected: oklcha(0.80, 0.12, 78.0, 0.13),
                input_bg: oklch(0.135, 0.011, INK),
                control: oklch(0.235, 0.014, INK),
                control_hover: oklch(0.27, 0.016, INK),
                ghost_hover: oklcha(0.92, 0.02, INK, 0.075),
                ghost_press: oklcha(0.92, 0.02, INK, 0.12),
                border: oklch(0.285, 0.015, INK),
                border_subtle: oklch(0.245, 0.013, INK),
                divider: oklch(0.255, 0.013, INK),
                text: oklch(0.955, 0.006, INK),
                text_secondary: oklch(0.80, 0.012, INK),
                text_muted: oklch(0.63, 0.014, INK),
                text_faint: oklch(0.48, 0.014, INK),
                accent: oklch(0.81, 0.135, 78.0),
                accent_hover: oklch(0.86, 0.125, 80.0),
                accent_soft: oklcha(0.81, 0.135, 78.0, 0.15),
                accent_fg: oklch(0.83, 0.13, 79.0),
                accent_text: oklch(0.21, 0.025, 70.0),
                success: oklch(0.80, 0.14, 160.0),
                success_soft: oklcha(0.80, 0.14, 160.0, 0.14),
                warning: oklch(0.78, 0.15, 55.0),
                warning_soft: oklcha(0.78, 0.15, 55.0, 0.15),
                danger: oklch(0.70, 0.18, 24.0),
                danger_soft: oklcha(0.70, 0.18, 24.0, 0.14),
                danger_soft_hover: oklcha(0.70, 0.18, 24.0, 0.24),
                modal_backdrop: oklcha(0.09, 0.012, INK, 0.62),
                modal_bg: oklch(0.205, 0.014, INK),
                shadow: oklcha(0.05, 0.01, INK, 0.55),
                status_bar: oklch(0.135, 0.011, INK),
                kbd_bg: oklch(0.225, 0.014, INK),
                switch_off: oklch(0.32, 0.016, INK),
            }
        } else {
            Self {
                dark,
                bg: oklch(0.988, 0.002, INK),
                sidebar: oklch(0.962, 0.006, INK),
                list_bg: oklch(0.976, 0.004, INK),
                card: oklch(1.0, 0.0, 0.0),
                card_hover: oklch(0.965, 0.005, INK),
                card_selected: oklcha(0.78, 0.13, 76.0, 0.20),
                input_bg: oklch(1.0, 0.0, 0.0),
                control: oklch(1.0, 0.0, 0.0),
                control_hover: oklch(0.955, 0.006, INK),
                ghost_hover: oklcha(0.35, 0.03, INK, 0.075),
                ghost_press: oklcha(0.35, 0.03, INK, 0.13),
                border: oklch(0.875, 0.008, INK),
                border_subtle: oklch(0.915, 0.006, INK),
                divider: oklch(0.925, 0.006, INK),
                text: oklch(0.215, 0.02, INK),
                text_secondary: oklch(0.40, 0.02, INK),
                text_muted: oklch(0.54, 0.016, INK),
                text_faint: oklch(0.68, 0.012, INK),
                accent: oklch(0.80, 0.14, 76.0),
                accent_hover: oklch(0.76, 0.145, 72.0),
                accent_soft: oklcha(0.78, 0.14, 76.0, 0.20),
                accent_fg: oklch(0.53, 0.12, 62.0),
                accent_text: oklch(0.21, 0.025, 70.0),
                success: oklch(0.54, 0.13, 158.0),
                success_soft: oklcha(0.62, 0.14, 158.0, 0.13),
                warning: oklch(0.60, 0.16, 50.0),
                warning_soft: oklcha(0.70, 0.16, 50.0, 0.15),
                danger: oklch(0.56, 0.20, 25.0),
                danger_soft: oklcha(0.60, 0.20, 25.0, 0.10),
                danger_soft_hover: oklcha(0.60, 0.20, 25.0, 0.18),
                modal_backdrop: oklcha(0.20, 0.02, INK, 0.36),
                modal_bg: oklch(1.0, 0.0, 0.0),
                shadow: oklcha(0.20, 0.03, INK, 0.18),
                status_bar: oklch(0.955, 0.006, INK),
                kbd_bg: oklch(0.975, 0.004, INK),
                switch_off: oklch(0.85, 0.01, INK),
            }
        }
    }

    /// Background and foreground for an entry's monogram tile, picked from a fixed set of hues
    /// by a stable hash of `name`, so the same entry always gets the same colour.
    pub fn monogram(&self, name: &str) -> (Color, Color) {
        const HUES: [f32; 8] = [28.0, 58.0, 95.0, 150.0, 190.0, 232.0, 280.0, 330.0];
        let hash = name
            .bytes()
            .fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619));
        let hue = HUES[(hash % HUES.len() as u32) as usize];
        if self.dark {
            (oklcha(0.72, 0.11, hue, 0.17), oklch(0.86, 0.10, hue))
        } else {
            (oklcha(0.70, 0.12, hue, 0.17), oklch(0.47, 0.13, hue))
        }
    }
}

/// The app's type scale (Inter, plus the system monospace face for secrets and codes).
pub mod font {
    use rune::tok::{Family, TextStyle};

    pub const DISPLAY: TextStyle = TextStyle::new(21.0, 600.0).tracking(-0.25);
    pub const TITLE: TextStyle = TextStyle::new(15.0, 600.0).tracking(-0.1);
    pub const HEADING: TextStyle = TextStyle::new(13.5, 600.0);
    pub const BODY: TextStyle = TextStyle::new(13.0, 400.0);
    pub const BODY_STRONG: TextStyle = TextStyle::new(13.0, 500.0);
    pub const LABEL: TextStyle = TextStyle::new(12.5, 500.0);
    pub const CAPTION: TextStyle = TextStyle::new(11.5, 400.0);
    pub const CAPTION_STRONG: TextStyle = TextStyle::new(11.5, 600.0);
    pub const OVERLINE: TextStyle = TextStyle::new(10.5, 600.0).tracking(0.8);
    pub const COUNT: TextStyle = TextStyle::new(11.5, 500.0).features("'tnum' 1");
    pub const KBD: TextStyle = TextStyle::new(10.5, 600.0).features("'tnum' 1");
    pub const MONO: TextStyle = TextStyle::new(14.0, 500.0).family(Family::SystemMono);
    pub const MONO_SMALL: TextStyle = TextStyle::new(12.5, 400.0).family(Family::SystemMono);
    pub const MONO_LARGE: TextStyle = TextStyle::new(22.0, 600.0)
        .family(Family::SystemMono)
        .tracking(1.5);
    pub const WORDMARK: TextStyle = TextStyle::new(16.5, 600.0).tracking(-0.3);
    pub const SPLASH_WORDMARK: TextStyle = TextStyle::new(34.0, 600.0).tracking(-0.7);
}
