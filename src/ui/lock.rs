//! The lock screen: the launch splash's last frame held still, with a passphrase field in the
//! slot under the wordmark. A wrong passphrase shakes the field while the key mark jams in its
//! lock; the right one turns the key a quarter turn, rings it, and the screen lifts off the vault.

use crate::app_state::AppState;
use crate::ui::kit;
use crate::ui::splash::{self, RING_PULSE, SLOT_H, SLOT_W};
use crate::ui::theme::Palette;
use rune::{Beat, Curve, Easing, El, MotionIntent, Sequence, TextEdit, Transition, Tx};
use std::f32::consts::FRAC_PI_2;
use std::time::Duration;

pub const PASSPHRASE_KEY: &str = "lock-passphrase";

/// How long the opening plays before the lock screen lifts.
pub const OPEN_SECS: f64 = 0.5;

/// A wrong passphrase: the field shakes its head.
static SHAKE: [Beat; 7] = [
    Beat::new(0.0),
    Beat::new(0.05)
        .translate(-10.0, 0.0)
        .easing(Easing::EASE_OUT),
    Beat::new(0.13).translate(9.0, 0.0),
    Beat::new(0.21).translate(-6.0, 0.0),
    Beat::new(0.29).translate(4.0, 0.0),
    Beat::new(0.36).translate(-2.0, 0.0),
    Beat::new(0.42).translate(0.0, 0.0).easing(Easing::EASE_OUT),
];

/// ...while the key tries to turn and jams.
static JAM: [Beat; 4] = [
    Beat::new(0.0),
    Beat::new(0.1).rotate(0.16).easing(Easing::EASE_OUT),
    Beat::new(0.2).rotate(-0.05),
    Beat::new(0.32).rotate(0.0),
];

/// The right passphrase: the key turns a quarter turn and seats.
static TURN: [Beat; 3] = [
    Beat::new(0.0),
    Beat::new(0.3).rotate(FRAC_PI_2).scale(1.06),
    Beat::new(0.42)
        .rotate(FRAC_PI_2)
        .scale(1.0)
        .easing(Easing::EASE_OUT),
];

/// The field drops away as the key turns.
static FIELD_OUT: [Beat; 2] = [
    Beat::new(0.0),
    Beat::new(0.22)
        .opacity(0.0)
        .translate(0.0, 8.0)
        .easing(Easing::EASE_IN),
];

/// gpg is checking: the ring breathes.
static BREATHE: [Beat; 3] = [
    Beat::new(0.0).opacity(0.0),
    Beat::new(0.55).opacity(0.5).scale(1.08),
    Beat::new(1.1).opacity(0.0).scale(1.0),
];

/// Seconds the opening still has to play at frame time `t`, or `None` when the lock isn't
/// opening. The first call starts its clock.
pub fn remaining(s: &mut AppState, t: f64) -> Option<f64> {
    let lock = s.lock.as_mut().filter(|l| l.opening)?;
    let t0 = *lock.opening_t0.get_or_insert(t);
    Some((OPEN_SECS - (t - t0)).max(0.0))
}

/// `AppSpec::poll` half: lifts the lock screen once its opening has played.
pub fn poll(s: &mut AppState, t: f64, tx: &mut Tx) -> bool {
    match remaining(s, t) {
        None => false,
        Some(left) if left <= 0.0 => {
            // A timer, not input, ends it: ask for the exit motion explicitly.
            tx.animated();
            s.finish_unlock();
            true
        }
        Some(left) => {
            tx.wake_after(Duration::from_secs_f64(left));
            false
        }
    }
}

pub fn lock_layer(s: &AppState, p: Palette) -> Option<El> {
    let lock = s.lock.as_ref()?;
    let n = lock.failures;

    // Keys change with each beat to replay a one-shot sequence; `Transition::none` swaps the
    // element in place instead of crossfading two copies.
    let tile = splash::mark_tile(p).transition(Transition::none());
    let tile = if lock.opening {
        tile.key("lock-mark-open").sequence(Sequence::new(&TURN))
    } else if n > 0 {
        tile.key(format!("lock-mark-{n}"))
            .sequence(Sequence::new(&JAM).release())
            .motion_intent(MotionIntent::JIGGLE)
    } else {
        tile.key("lock-mark")
    };
    let ring = if lock.opening {
        Some(
            splash::ring(p)
                .key("lock-ring-open")
                .sequence(Sequence::new(&RING_PULSE)),
        )
    } else if lock.checking {
        Some(
            splash::ring(p)
                .key("lock-ring-check")
                .sequence(Sequence::new(&BREATHE).repeating()),
        )
    } else {
        None
    };
    let mut mark = splash::mark_box();
    if let Some(ring) = ring {
        mark = mark.child(ring);
    }
    let mark = mark.child(tile);

    // Red until something new is typed.
    let wrong = n > 0 && lock.passphrase.text.is_empty();
    let field = kit::passphrase_input(
        PASSPHRASE_KEY,
        if wrong {
            "GPG passphrase. Wrong passphrase, try again"
        } else {
            "GPG passphrase"
        },
        &lock.passphrase,
        "GPG passphrase",
        wrong,
        p,
        lock_passphrase,
        AppState::submit_unlock,
    )
    .w(SLOT_W)
    .h(SLOT_H)
    .transition(Transition::none());
    let field = if lock.opening {
        field
            .key("lock-field-open")
            .sequence(Sequence::new(&FIELD_OUT))
    } else if n > 0 {
        field
            .key(format!("lock-field-{n}"))
            .sequence(Sequence::new(&SHAKE).release())
            .motion_intent(MotionIntent::JIGGLE)
    } else {
        field.key("lock-field")
    };

    Some(
        splash::stack(mark, splash::wordmark(p), splash::tagline(p), field)
            .key("lock-screen")
            .role("dialog")
            .label("passGUI is locked")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .fill(p.bg)
            // Traps focus (the field takes it) and keeps the vault behind it inert.
            .modal_trap()
            .transition(Transition::asymmetric(
                Transition::opacity(),
                Transition::scale(1.04),
            ))
            .transition_motion(
                Curve::tween(0.22, Easing::EASE_OUT),
                Curve::tween(0.34, Easing::EASE_IN),
            ),
    )
}

fn lock_passphrase(s: &mut AppState) -> &mut TextEdit {
    match s.lock.as_mut() {
        Some(lock) => &mut lock.passphrase,
        None => &mut s.search,
    }
}
