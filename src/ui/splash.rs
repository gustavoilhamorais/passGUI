//! The launch splash, played once per windowed start: the brand mark turns in like a key in a
//! lock, a brass ring pulses out from it and the wordmark rises beneath, then the layer fades
//! into the vault. A press or any key skips it.

use crate::app_state::AppState;
use crate::ui::icons::brand_mark_pixels;
use crate::ui::theme::{Palette, font};
use rune::{Anim, Beat, Curve, Easing, El, Sequence, Transition, Tx, col, el, row, text};
use std::time::Duration;

/// How long the splash holds, from its first frame, before it fades out.
pub const SPLASH_SECS: f64 = 1.5;

const MARK: f32 = 96.0;
const MARK_RADIUS: f32 = 24.0;

static MARK_IN: [Beat; 3] = [
    Beat::new(0.0).opacity(0.0).scale(0.7).rotate(-0.6),
    Beat::new(0.5)
        .opacity(1.0)
        .scale(1.05)
        .rotate(0.08)
        .easing(Easing::EASE_OUT),
    Beat::new(0.72).scale(1.0).rotate(0.0),
];

static RING_PULSE: [Beat; 3] = [
    Beat::new(0.0).opacity(0.0).scale(0.92),
    Beat::new(0.12)
        .opacity(0.7)
        .scale(1.0)
        .easing(Easing::EASE_OUT),
    Beat::new(0.95)
        .opacity(0.0)
        .scale(1.5)
        .easing(Easing::EASE_OUT),
];

static RISE: [Beat; 2] = [
    Beat::new(0.0).opacity(0.0).translate(0.0, 10.0),
    Beat::new(0.45)
        .opacity(1.0)
        .translate(0.0, 0.0)
        .easing(Easing::EASE_OUT),
];

/// Seconds the splash still has to hold at frame time `t`, or `None` when none is up. The first
/// call starts its clock, so a slow window creation doesn't eat into it.
pub fn remaining(s: &mut AppState, t: f64) -> Option<f64> {
    if !s.splash {
        return None;
    }
    let t0 = *s.splash_t0.get_or_insert(t);
    Some((SPLASH_SECS - (t - t0)).max(0.0))
}

/// `AppSpec::poll`: fades the splash out once it has held for [`SPLASH_SECS`].
pub fn poll(s: &mut AppState, t: f64, tx: &mut Tx) -> bool {
    match remaining(s, t) {
        None => false,
        Some(left) if left <= 0.0 => {
            // A timer, not input, ends it: ask for the exit fade explicitly.
            tx.animated();
            s.dismiss_splash();
            true
        }
        Some(left) => {
            tx.wake_after(Duration::from_secs_f64(left));
            false
        }
    }
}

pub fn splash_layer(s: &AppState, p: Palette) -> Option<El> {
    if !s.splash {
        return None;
    }

    let mark = el()
        .size(MARK, MARK)
        .child(
            el().key("splash-ring")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .radius(MARK_RADIUS)
                .border(2.0, p.accent)
                .sequence(Sequence::new(&RING_PULSE).delay(0.42)),
        )
        .child(
            el().key("splash-mark")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .radius(MARK_RADIUS)
                .shadow(0.0, 48.0, p.accent.alpha(0.22))
                .shadow(10.0, 28.0, p.shadow)
                .pixels(brand_mark_pixels())
                .sequence(Sequence::new(&MARK_IN)),
        );

    let wordmark = row()
        .sequence(Sequence::new(&RISE).delay(0.28))
        .child(text("pass").font(font::SPLASH_WORDMARK).color(p.text))
        .child(text("GUI").font(font::SPLASH_WORDMARK).color(p.accent_fg));

    let tagline = text("UNIX PASSWORD STORE")
        .font(font::OVERLINE)
        .color(p.text_muted)
        .sequence(Sequence::new(&RISE).delay(0.42));

    Some(
        col()
            .key("splash")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .center()
            .gap(22.0)
            .fill(p.bg)
            .a11y_hidden()
            .on_press(|s: &mut AppState| s.dismiss_splash())
            .key_layer(|s: &mut AppState, _key, _tx| {
                s.dismiss_splash();
                false
            })
            .transition(Transition::opacity())
            .transition_motion(Anim::INSTANT, Curve::tween(0.32, Easing::EASE_IN))
            .child(mark)
            .child(col().items_center().gap(8.0).child(wordmark).child(tagline)),
    )
}
