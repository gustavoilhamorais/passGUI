//! The onboarding: a full-window guide from "where are your passwords?" to an open vault. A wide
//! window splits into an animated illustration ([`super::illustrations`]) beside the step; a
//! narrow one puts a smaller illustration above it. Each step's blocks rise in one after another.

use crate::app_state::AppState;
use crate::generator::assess_strength;
use crate::onboarding::{Onboarding, Origin, Step};
use crate::setup::{self, KexAdvice, RemoteReport};
use crate::ui::glyphs;
use crate::ui::icons::brand_mark_pixels;
use crate::ui::illustrations::{Art, illustration};
use crate::ui::kit::{self, RADIUS, RADIUS_LG, Tone};
use crate::ui::theme::{Palette, font};
use rune::{
    Beat, Color, Cursor, Easing, El, FileDialogOptions, Icon, MotionIntent, ScrollSpec, Sequence,
    TextEdit, Transition, col, el, icon, row, text,
};
use std::f32::consts::TAU;

/// The narrowest window that shows the illustration beside the step.
pub const SIDE_BY_SIDE_MIN_W: f32 = 820.0;

/// A step's blocks rise into place.
static RISE: [Beat; 2] = [
    Beat::new(0.0).opacity(0.0).translate(0.0, 12.0),
    Beat::new(0.42)
        .opacity(1.0)
        .translate(0.0, 0.0)
        .easing(Easing::ENTER),
];

/// An error shakes its head.
static SHAKE: [Beat; 6] = [
    Beat::new(0.0),
    Beat::new(0.05)
        .translate(-8.0, 0.0)
        .easing(Easing::EASE_OUT),
    Beat::new(0.13).translate(7.0, 0.0),
    Beat::new(0.21).translate(-4.0, 0.0),
    Beat::new(0.29).translate(2.0, 0.0),
    Beat::new(0.36).translate(0.0, 0.0).easing(Easing::EASE_OUT),
];

/// A busy button's spinner.
static SPIN: [Beat; 2] = [
    Beat::new(0.0).rotate(0.0),
    Beat::new(0.9).rotate(TAU).easing(Easing::LINEAR),
];

pub fn onboarding_layer(s: &AppState, p: Palette, (window_w, window_h): (f32, f32)) -> Option<El> {
    let ob = s.onboarding.as_deref()?;
    let wide = window_w >= SIDE_BY_SIDE_MIN_W;
    let art = art_for(ob);

    let mut content = col()
        .key("onb-content")
        .w_full()
        .max_w(520.0)
        .px(if wide { 44.0 } else { 24.0 })
        .pt(if wide { 32.0 } else { 8.0 })
        .pb(32.0)
        .gap(14.0);
    if !wide {
        let size = if window_h < 560.0 { 104.0 } else { 140.0 };
        content = content.child(
            row()
                .w_full()
                .justify_center()
                .child(illustration(art, size, p)),
        );
    }
    for (i, block) in step_blocks(s, ob, p).into_iter().enumerate() {
        // A wrapper of its own, so the block keeps its key (buttons, fields) for tests and a11y.
        content = content.child(
            col()
                .key(format!("onb-{}-{i}", step_name(ob.step)))
                .w_full()
                .sequence(Sequence::new(&RISE).delay(0.05 * i as f64))
                .child(block),
        );
    }

    // The spacers centre a short step and shrink away when it has to scroll.
    let scroller = col()
        .key("onb-scroll")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .scroll(ScrollSpec::default())
        .items_center()
        .child(el().grow(1.0).min_h(0.0))
        .child(content)
        .child(el().grow(1.0).min_h(0.0));

    let mut body = row().key("onb-body").w_full().grow(1.0).min_h(0.0);
    if wide {
        let panel_w = (window_w * 0.42).clamp(320.0, 470.0);
        let size = (panel_w - 80.0).min(window_h - 200.0).clamp(180.0, 300.0);
        body = body.child(
            col()
                .key("onb-art-panel")
                .w(panel_w)
                .h_full()
                .center()
                .gap(18.0)
                .fill(p.sidebar)
                .border_sides([0.0, 1.0, 0.0, 0.0], p.border_subtle)
                .child(illustration(art, size, p))
                .child(
                    text(art_caption(ob.step))
                        .key(format!("onb-art-caption-{}", step_name(ob.step)))
                        .font(font::OVERLINE)
                        .color(p.text_faint)
                        .sequence(Sequence::new(&RISE).delay(0.3)),
                ),
        );
    }
    body = body.child(scroller);

    Some(
        col()
            .key("onboarding")
            .role("dialog")
            .label("Set up passGUI")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .fill(p.bg)
            // Traps focus and keeps the (empty) window behind it inert.
            .modal_trap()
            .on_escape(|s: &mut AppState, _| s.close_onboarding())
            .transition(Transition::opacity())
            .child(header(ob, p))
            .child(body),
    )
}

fn step_name(step: Step) -> &'static str {
    match step {
        Step::Install => "install",
        Step::Welcome => "welcome",
        Step::Local => "local",
        Step::Remote => "remote",
        Step::Create => "create",
        Step::Orkestia => "orkestia",
        Step::Git => "git",
        Step::Done => "done",
    }
}

fn art_for(ob: &Onboarding) -> Art {
    match ob.step {
        Step::Install => Art::Install,
        Step::Welcome => Art::Welcome,
        Step::Local => Art::Local,
        Step::Remote => Art::Remote {
            secure: ob
                .remote
                .as_ref()
                .and_then(|r| r.advice.as_ref())
                .map(|a| *a == KexAdvice::MlKem),
        },
        Step::Create => Art::Create {
            busy: ob.busy.is_some(),
        },
        // A vault reached over a secured connection, like a clone over SSH.
        Step::Orkestia => Art::Remote { secure: None },
        Step::Git => Art::Git,
        Step::Done => Art::Done,
    }
}

fn art_caption(step: Step) -> &'static str {
    match step {
        Step::Install => "ONE PACKAGE AWAY",
        Step::Welcome => "YOUR PASSWORDS, YOUR FILES",
        Step::Local => "ALREADY ON THIS COMPUTER",
        Step::Remote => "OVER SSH, POST-QUANTUM",
        Step::Create => "A FRESH KEY AND VAULT",
        Step::Orkestia => "YOUR ORGANIZATION'S VAULT",
        Step::Git => "EVERY CHANGE REMEMBERED",
        Step::Done => "READY WHEN YOU ARE",
    }
}

fn header(ob: &Onboarding, p: Palette) -> El {
    let stage = ob.step.stage();
    let mut dots = row()
        .key("onb-progress")
        .role("progressbar")
        .label(format!("Step {} of 4", stage + 1))
        .gap(6.0)
        .center_y();
    for i in 0..4 {
        dots = dots.child(
            el().key(format!("onb-dot-{i}"))
                .h(6.0)
                .w(if i == stage { 22.0 } else { 6.0 })
                .radius(3.0)
                .fill(if i <= stage { p.accent } else { p.border }),
        );
    }
    row()
        .key("onb-header")
        .w_full()
        .h(56.0)
        .px(18.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], p.border_subtle)
        .child(
            row()
                .grow(1.0)
                .gap(10.0)
                .center_y()
                .child(
                    el().size(26.0, 26.0)
                        .radius(7.0)
                        .pixels(brand_mark_pixels()),
                )
                .child(
                    row()
                        .child(text("pass").font(font::WORDMARK).color(p.text))
                        .child(text("GUI").font(font::WORDMARK).color(p.accent_fg)),
                ),
        )
        .child(dots)
        .child(
            row().grow(1.0).justify_end().child(
                kit::icon_button("onb-close", &glyphs::CLOSE, "Close setup", p)
                    .on_press(|s: &mut AppState| s.close_onboarding()),
            ),
        )
}

fn step_blocks(s: &AppState, ob: &Onboarding, p: Palette) -> Vec<El> {
    match ob.step {
        Step::Orkestia => orkestia_step(s, p),
        Step::Install => install_step(ob, p),
        Step::Welcome => welcome_step(ob, p),
        Step::Local => local_step(ob, p),
        Step::Remote => remote_step(ob, p),
        Step::Create => create_step(ob, p),
        Step::Git => git_step(ob, p),
        Step::Done => done_step(ob, p),
    }
}

// --- Steps -------------------------------------------------------------------------------

fn install_step(ob: &Onboarding, p: Palette) -> Vec<El> {
    let mut blocks = vec![heading(
        "ONE THING FIRST",
        "Install pass",
        "passGUI is a window onto pass, the standard unix password manager, and pass isn't installed on this computer yet.",
        p,
    )];
    match &ob.install.command {
        Some(cmd) => {
            blocks.push(
                col()
                    .w_full()
                    .gap(8.0)
                    .child(caption(&format!("On {}, run this in a terminal:", ob.install.distro), p))
                    .child(command_block("onb-install-cmd", cmd, "Copy install command", p)),
            );
        }
        None => blocks.push(paragraph(
            "Install the pass package (some distributions call it password-store) with your package manager; passwordstore.org lists them all.",
            p,
        )),
    }
    blocks.push(caption(
        "pass brings GnuPG along, which does the encrypting. Come back here once it's installed.",
        p,
    ));
    blocks.extend(error_block(ob, p));
    blocks.push(actions(
        vec![primary_button(
            "onb-recheck",
            "Check again",
            Some(&glyphs::REFRESH),
            ob.busy,
            p,
            |s| s.onboarding_recheck(),
        )],
        p,
    ));
    blocks
}

fn welcome_step(ob: &Onboarding, p: Palette) -> Vec<El> {
    let found = match ob.found.first() {
        Some(f) if ob.found.len() == 1 => Some(format!("Found {}", setup::tilde(&f.path))),
        Some(_) => Some(format!("Found {} vaults", ob.found.len())),
        None => None,
    };
    vec![
        heading(
            "WELCOME TO PASSGUI",
            "Where are your passwords?",
            "passGUI works on top of pass: every password is a small GPG-encrypted file in a folder you own. Pick how to start.",
            p,
        ),
        choice_card(
            "onb-choice-local",
            &glyphs::FOLDER,
            "Use a vault on this computer",
            "Point passGUI at a pass folder you already have",
            found.as_deref(),
            p,
            |s| s.onboarding_go(Step::Local),
        ),
        choice_card(
            "onb-choice-remote",
            &glyphs::GLOBE,
            "Clone a vault over SSH",
            "Bring your pass git repository from a server",
            None,
            p,
            |s| s.onboarding_go(Step::Remote),
        ),
        choice_card(
            "onb-choice-new",
            &glyphs::KEY,
            "Start a new vault",
            "Create a GPG key and an empty vault in a minute",
            None,
            p,
            |s| s.onboarding_go(Step::Create),
        ),
        choice_card(
            "onb-choice-orkestia",
            &glyphs::VAULT,
            "Connect an Orkestia Vault",
            "Your organization's secrets, with an Orkestia API key",
            None,
            p,
            |s| {
                s.reset_orkestia_form();
                s.onboarding_go(Step::Orkestia)
            },
        ),
    ]
}

fn orkestia_step(s: &AppState, p: Palette) -> Vec<El> {
    let form = &s.orkestia.form;
    let testing = form.busy == Some("Testing…");
    vec![
        heading(
            "ORKESTIA VAULT",
            "Connect an Orkestia Vault",
            "For each secret your API key can see, passGUI shows who may use it, where it may be sent and what happened to it. Values stay sealed. Test the connection first; nothing is saved until you connect.",
            p,
        ),
        crate::ui::orkestia::connect_form(form, p),
        actions(
            vec![
                back_button(p),
                if testing {
                    busy_button("onb-orkestia-test", "Testing…", false, p)
                } else {
                    kit::button(
                        "onb-orkestia-test",
                        "Test connection",
                        Some(&glyphs::SHIELD),
                        Tone::Secondary,
                        p,
                    )
                    .on_press(|s: &mut AppState| s.orkestia_test())
                },
                primary_button(
                    "onb-orkestia-connect",
                    "Connect",
                    Some(&glyphs::VAULT),
                    form.busy.filter(|_| !testing),
                    p,
                    |s| s.orkestia_connect(),
                ),
            ],
            p,
        ),
    ]
}

fn local_step(ob: &Onboarding, p: Palette) -> Vec<El> {
    let mut blocks = vec![heading(
        "EXISTING VAULT",
        "Use a vault on this computer",
        "Choose the folder that holds your .gpg-id and your encrypted entries.",
        p,
    )];
    if !ob.found.is_empty() {
        let typed = setup::expand_home(&ob.local_path.text);
        let mut list = col()
            .w_full()
            .gap(8.0)
            .child(caption("Found on this computer", p));
        for (i, store) in ob.found.iter().enumerate() {
            let path = store.path.clone();
            let selected = typed == store.path;
            let detail = format!(
                "{} {}{}",
                store.entries,
                if store.entries == 1 {
                    "entry"
                } else {
                    "entries"
                },
                if store.git { " · git" } else { "" }
            );
            let mut card = row()
                .key(format!("onb-found-{i}"))
                .role("radio")
                .label(format!("{} ({detail})", setup::tilde(&store.path)))
                .checked(selected)
                .w_full()
                .padding(12.0)
                .gap(12.0)
                .center_y()
                .radius(RADIUS_LG)
                .cursor(Cursor::Pointer)
                .on_press(move |s: &mut AppState| s.onboarding_pick_found(path.clone()))
                .child(icon_tile(&glyphs::FOLDER, p))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            text(setup::tilde(&store.path))
                                .font(font::MONO_SMALL)
                                .color(p.text)
                                .truncate(),
                        )
                        .child(text(detail).font(font::CAPTION).color(p.text_muted)),
                );
            card = if selected {
                card.fill(p.card_selected)
                    .border(1.0, p.accent.alpha(0.55))
                    .child(icon(&glyphs::CHECK, 16.0).color(p.accent_fg))
            } else {
                card.fill(p.card)
                    .hover_fill(p.card_hover)
                    .border(1.0, p.border_subtle)
            };
            list = list.child(card);
        }
        blocks.push(list);
    }
    blocks.push(
        col()
            .w_full()
            .gap(6.0)
            .child(field_label("Vault folder", p))
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(
                        kit::input(
                            "onb-local-path",
                            "Vault folder",
                            &ob.local_path,
                            "~/.password-store",
                            Some(&glyphs::FOLDER),
                            p,
                            local_path,
                        )
                        .grow(1.0)
                        .w(0.0)
                        .min_w(0.0),
                    )
                    .child(
                        kit::button("onb-local-browse", "Browse…", None, Tone::Secondary, p)
                            .label("Browse for the vault folder")
                            .on_press_tx(|_s: &mut AppState, tx| {
                                let options = FileDialogOptions {
                                    title: "Choose your pass vault".into(),
                                    ..FileDialogOptions::new()
                                };
                                tx.open_folder(options, |s: &mut AppState, result, _tx| {
                                    if let Ok(Some(path)) = result {
                                        s.onboarding_pick_found(path);
                                    }
                                });
                            }),
                    ),
            ),
    );
    blocks.extend(error_block(ob, p));
    blocks.push(actions(
        vec![
            back_button(p),
            primary_button(
                "onb-local-continue",
                "Use this vault",
                None,
                ob.busy,
                p,
                |s| s.onboarding_use_local(),
            ),
        ],
        p,
    ));
    blocks
}

fn remote_step(ob: &Onboarding, p: Palette) -> Vec<El> {
    let mut blocks = vec![
        heading(
            "REMOTE VAULT",
            "Clone a vault over SSH",
            "passGUI clones your pass git repository with your SSH keys, and checks how well the connection is protected.",
            p,
        ),
        col()
            .w_full()
            .gap(6.0)
            .child(field_label("Repository", p))
            .child(kit::input(
                "onb-remote-url",
                "Repository",
                &ob.remote_url,
                "git@example.org:you/password-store.git",
                Some(&glyphs::GLOBE),
                p,
                remote_url,
            )),
        col()
            .w_full()
            .gap(6.0)
            .child(field_label("Clone into", p))
            .child(kit::input(
                "onb-remote-dest",
                "Clone into",
                &ob.remote_dest,
                "~/.password-store",
                Some(&glyphs::FOLDER),
                p,
                remote_dest,
            )),
    ];
    if let Some(report) = &ob.remote {
        blocks.extend(kex_card(report, p));
    }
    blocks.extend(error_block(ob, p));
    let testing = ob.busy == Some("Connecting…");
    blocks.push(actions(
        vec![
            back_button(p),
            if testing {
                busy_button("onb-remote-test", "Connecting…", false, p)
            } else {
                kit::button(
                    "onb-remote-test",
                    "Test connection",
                    Some(&glyphs::SHIELD),
                    Tone::Secondary,
                    p,
                )
                .on_press(|s: &mut AppState| s.onboarding_test_remote())
            },
            primary_button(
                "onb-remote-clone",
                "Clone vault",
                Some(&glyphs::PULL),
                ob.busy.filter(|_| !testing),
                p,
                |s| s.onboarding_clone(),
            ),
        ],
        p,
    ));
    blocks
}

/// What the connection test (or clone) showed about the key exchange.
fn kex_card(report: &RemoteReport, p: Palette) -> Option<El> {
    let Some(target) = &report.target else {
        // Not SSH (a path, https): nothing to judge, but say it was reached.
        return report.result.is_ok().then(|| {
            callout(
                "onb-kex-card",
                &glyphs::CHECK,
                p.success,
                p.success_soft,
                "Reached the repository",
                Some("It isn't an SSH address, so there's no key exchange to check.".into()),
                None,
                p,
            )
        });
    };
    let kex = report.kex.as_deref()?;
    let reached = if report.result.is_ok() {
        " Reached the repository."
    } else {
        ""
    };
    let (glyph, fg, bg, title, mut body) = match &report.advice {
        Some(KexAdvice::MlKem) => (
            &glyphs::SHIELD,
            p.success,
            p.success_soft,
            "Post-quantum protected",
            format!(
                "This connection used ML-KEM ({kex}): recordings of it stay unreadable even to a future quantum computer.{reached}"
            ),
        ),
        _ if setup::kex_is_post_quantum(kex) => (
            &glyphs::SHIELD,
            p.accent_fg,
            p.accent_soft,
            "Post-quantum, but not ML-KEM",
            format!(
                "This connection used {kex}. ML-KEM ({}) is its NIST-standard successor and OpenSSH 10's default.{reached}",
                setup::MLKEM_KEX
            ),
        ),
        _ => (
            &glyphs::ALERT,
            p.warning,
            p.warning_soft,
            "Not quantum-safe",
            format!(
                "This connection used {kex}, which a future quantum computer could break, exposing recordings of today's traffic. Prefer ML-KEM.{reached}"
            ),
        ),
    };
    let snippet = match &report.advice {
        Some(KexAdvice::UpgradeClient) => {
            let version = report.client.short_version();
            let version = if version.is_empty() {
                String::new()
            } else {
                format!(" ({version})")
            };
            body.push_str(&format!(
                "\n\nYour OpenSSH{version} predates ML-KEM: update it to 9.9 or newer, then add this to ~/.ssh/config:"
            ));
            Some(setup::ssh_config_snippet(&target.host))
        }
        Some(KexAdvice::EnableInConfig { snippet }) => {
            body.push_str(
                "\n\nYour ssh supports ML-KEM but doesn't offer it to this server. Add this to ~/.ssh/config:",
            );
            Some(snippet.clone())
        }
        Some(KexAdvice::UpgradeServer) => {
            body.push_str(
                "\n\nYour ssh offered ML-KEM, but the server doesn't support it yet: its OpenSSH needs 9.9 or newer.",
            );
            None
        }
        _ => None,
    };
    let extra = snippet.map(|sn| command_block("onb-kex-snippet", &sn, "Copy ssh config", p));
    Some(callout(
        "onb-kex-card",
        glyph,
        fg,
        bg,
        title,
        Some(body),
        extra,
        p,
    ))
}

fn create_step(ob: &Onboarding, p: Palette) -> Vec<El> {
    let empty = ob.passphrase.text.is_empty();
    let mut blocks = vec![
        heading(
            "NEW VAULT",
            "Start a new vault",
            &format!(
                "passGUI makes you a GPG key (Ed25519, no expiry) and an empty vault encrypted to it, in {}.",
                setup::tilde(&ob.new_dest)
            ),
            p,
        ),
        col()
            .w_full()
            .gap(6.0)
            .child(field_label("E-mail", p))
            .child(kit::input(
                "onb-email",
                "E-mail",
                &ob.email,
                "you@example.org",
                Some(&glyphs::USER),
                p,
                email,
            ))
            .child(caption("Names your key. It isn't sent anywhere.", p)),
    ];

    let mut pass = col()
        .w_full()
        .gap(6.0)
        .child(field_label("Passphrase", p))
        .child(kit::passphrase_input(
            "onb-passphrase",
            "Passphrase",
            &ob.passphrase,
            "Unlocks your key",
            false,
            p,
            passphrase,
            |s| s.onboarding_create(false),
        ));
    if !empty {
        let health = assess_strength(&ob.passphrase.text);
        pass = pass
            .child(kit::strength_meter(health.level, 4.0, p))
            .child(el().h(4.0))
            .child(field_label("Repeat passphrase", p))
            .child(kit::passphrase_input(
                "onb-passphrase2",
                "Repeat passphrase",
                &ob.confirm,
                "The same again",
                !ob.confirm.text.is_empty() && ob.passphrase_mismatch(),
                p,
                confirm,
                |s| s.onboarding_create(false),
            ));
        if !ob.confirm.text.is_empty() && ob.passphrase_mismatch() {
            pass = pass.child(
                text("The passphrases don't match.")
                    .key("onb-mismatch")
                    .font(font::CAPTION)
                    .color(p.danger),
            );
        }
    }
    blocks.push(pass);
    if empty {
        blocks.push(callout(
            "onb-no-passphrase",
            &glyphs::ALERT,
            p.warning,
            p.warning_soft,
            "No passphrase",
            Some(
                "Anyone who gets a copy of your files (a backup, a lost laptop, malware running as you) could read every password, and passGUI won't be able to lock your vault."
                    .into(),
            ),
            None,
            p,
        ));
    }
    if let Some(fpr) = &ob.existing_key {
        blocks.push(callout(
            "onb-existing-key",
            &glyphs::KEY,
            p.accent_fg,
            p.accent_soft,
            "This computer already has a key for that e-mail",
            Some(format!(
                "Fingerprint {}. Use it for the new vault?",
                short_fpr(fpr)
            )),
            Some(
                kit::button("onb-use-existing", "Use that key", None, Tone::Secondary, p)
                    .on_press(|s: &mut AppState| s.onboarding_create(true)),
            ),
            p,
        ));
    } else {
        blocks.extend(error_block(ob, p));
    }
    blocks.push(actions(
        vec![
            back_button(p),
            primary_button(
                "onb-create",
                if empty {
                    "Create without passphrase"
                } else {
                    "Create vault"
                },
                Some(&glyphs::KEY),
                ob.busy,
                p,
                |s| s.onboarding_create(false),
            ),
        ],
        p,
    ));
    blocks
}

fn git_step(ob: &Onboarding, p: Palette) -> Vec<El> {
    let point = |glyph: &'static Icon, label: &str| {
        row()
            .w_full()
            .gap(12.0)
            .center_y()
            .child(icon_tile(glyph, p))
            .child(
                text(label.to_owned())
                    .font(font::BODY)
                    .color(p.text_secondary)
                    .wrap()
                    .grow(1.0)
                    .min_w(0.0),
            )
    };
    let mut blocks = vec![
        heading(
            "HISTORY",
            "Keep a history with git?",
            "pass can record every change as a git commit, so nothing is ever lost by accident.",
            p,
        ),
        col()
            .w_full()
            .gap(10.0)
            .child(point(
                &glyphs::BRANCH,
                "Every add, edit and delete becomes a commit you can look back on or undo.",
            ))
            .child(point(
                &glyphs::PUSH,
                "Sync between computers with pass git push, to a remote you control.",
            ))
            .child(point(
                &glyphs::REFRESH,
                "Not now? Turn it on any time with pass git init.",
            )),
    ];
    blocks.extend(error_block(ob, p));
    blocks.push(actions(
        vec![
            kit::button("onb-git-skip", "Not now", None, Tone::Ghost, p)
                .on_press(|s: &mut AppState| s.onboarding_git(false)),
            primary_button(
                "onb-git-init",
                "Turn on git",
                Some(&glyphs::BRANCH),
                ob.busy,
                p,
                |s| s.onboarding_git(true),
            ),
        ],
        p,
    ));
    blocks
}

fn done_step(ob: &Onboarding, p: Palette) -> Vec<El> {
    let Some(store) = &ob.store else {
        return vec![heading("ALL SET", "Your vault is ready", "", p)];
    };
    let shown = setup::tilde(&store.path);
    let intro = match ob.origin {
        Some(Origin::Created) => {
            "Your key and vault are ready. Add your first password with New item.".to_owned()
        }
        Some(Origin::Remote) => format!("Cloned into {shown}, with its git history."),
        _ => format!("passGUI will open {shown} from now on."),
    };
    let key = match (&ob.fingerprint, store.recipients.as_slice()) {
        (Some(fpr), _) => short_fpr(fpr),
        (None, []) => "—".to_owned(),
        (None, rs) => rs.join(", "),
    };
    let rows = vec![
        kit::kv_row(&glyphs::FOLDER, "Folder", &shown, p),
        kit::kv_row(&glyphs::KEY, "Encrypted for", &key, p),
        kit::kv_row(&glyphs::LAYERS, "Entries", &store.entries.to_string(), p),
        kit::kv_row(
            &glyphs::BRANCH,
            "History",
            if store.git { "git" } else { "Off" },
            p,
        ),
    ];
    let mut blocks = vec![
        heading("ALL SET", "Your vault is ready", &intro, p),
        kit::group("onb-summary", rows, p),
    ];
    if !store.missing_keys.is_empty() {
        blocks.push(callout(
            "onb-missing-keys",
            &glyphs::ALERT,
            p.warning,
            p.warning_soft,
            "Its secret key isn't on this computer",
            Some(format!(
                "The vault is encrypted for {}. Entries won't open until you import that key (gpg --import your-key.asc).",
                store.missing_keys.join(", ")
            )),
            None,
            p,
        ));
    }
    // A clone over SSH: how safe that connection was, and the ML-KEM suggestion when it wasn't,
    // which a clone that worked first time would otherwise never show.
    if ob.origin == Some(Origin::Remote)
        && let Some(report) = ob.remote.as_ref().filter(|r| r.target.is_some())
    {
        blocks.extend(kex_card(report, p));
    }
    if store.path != setup::default_store_dir() {
        blocks.push(
            col()
                .w_full()
                .gap(8.0)
                .child(caption(
                    "The pass command looks in ~/.password-store. To use this vault from a terminal too, add this to your shell profile:",
                    p,
                ))
                .child(command_block(
                    "onb-env-cmd",
                    &format!("export PASSWORD_STORE_DIR={}", setup::shell_path(&store.path)),
                    "Copy export line",
                    p,
                )),
        );
    }
    blocks.push(actions(
        vec![
            kit::button(
                "onb-finish",
                "Open vault",
                Some(&glyphs::LOCK),
                Tone::Primary,
                p,
            )
            .on_press(|s: &mut AppState| s.onboarding_finish()),
        ],
        p,
    ));
    blocks
}

// --- Pieces ------------------------------------------------------------------------------

fn heading(overline: &str, title: &str, body: &str, p: Palette) -> El {
    let mut c = col()
        .w_full()
        .gap(8.0)
        .child(kit::overline(overline, p))
        .child(
            text(title.to_owned())
                .font(font::DISPLAY)
                .color(p.text)
                .wrap(),
        );
    if !body.is_empty() {
        c = c.child(paragraph(body, p));
    }
    c
}

fn paragraph(body: &str, p: Palette) -> El {
    text(body.to_owned())
        .font(font::BODY)
        .color(p.text_muted)
        .wrap()
        .w_full()
}

fn caption(body: &str, p: Palette) -> El {
    text(body.to_owned())
        .font(font::CAPTION)
        .color(p.text_muted)
        .wrap()
        .w_full()
}

fn field_label(label: &str, p: Palette) -> El {
    text(label.to_owned())
        .font(font::LABEL)
        .color(p.text_secondary)
}

fn icon_tile(glyph: &'static Icon, p: Palette) -> El {
    el().size(36.0, 36.0)
        .radius(RADIUS + 2.0)
        .center()
        .fill(p.accent_soft)
        .child(icon(glyph, 18.0).color(p.accent_fg))
}

/// One of the welcome step's three ways in.
fn choice_card(
    key: &'static str,
    glyph: &'static Icon,
    title: &str,
    hint: &str,
    badge: Option<&str>,
    p: Palette,
    f: fn(&mut AppState),
) -> El {
    let mut titles = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(2.0)
        .child(text(title.to_owned()).font(font::BODY_STRONG).color(p.text))
        .child(
            text(hint.to_owned())
                .font(font::CAPTION)
                .color(p.text_muted)
                .wrap(),
        );
    if let Some(b) = badge {
        titles = titles.child(row().pt(4.0).child(kit::icon_badge(
            &glyphs::CHECK,
            b,
            p.success,
            p.success_soft,
        )));
    }
    let card = row()
        .key(key)
        .role("button")
        .label(title.to_owned())
        .w_full()
        .min_h(68.0)
        .px(14.0)
        .py(12.0)
        .gap(14.0)
        .center_y()
        .radius(RADIUS_LG)
        .fill(p.card)
        .hover_fill(p.card_hover)
        .border(1.0, p.border_subtle)
        .hover_border(p.accent.alpha(0.5))
        .press_brightness(0.96)
        .shadow(1.0, 2.0, p.shadow.alpha(0.10))
        .cursor(Cursor::Pointer)
        .hover_group()
        .on_press(f)
        .child(
            el().size(40.0, 40.0)
                .radius(RADIUS_LG)
                .center()
                .fill(p.accent_soft)
                .child(icon(glyph, 20.0).color(p.accent_fg)),
        )
        .child(titles);
    card.child(
        icon(&glyphs::CHEVRON_RIGHT, 16.0)
            .color(p.text_faint)
            .group_color(p.accent_fg),
    )
}

/// A tinted box with an icon, a title, a body, and optionally something under them.
#[allow(clippy::too_many_arguments)]
fn callout(
    key: &str,
    glyph: &'static Icon,
    fg: Color,
    bg: Color,
    title: &str,
    body: Option<String>,
    extra: Option<El>,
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
    if let Some(x) = extra {
        texts = texts.child(el().h(4.0)).child(x);
    }
    row()
        .key(key.to_owned())
        .role("note")
        .label(title.to_owned())
        .w_full()
        .padding(12.0)
        .gap(12.0)
        .radius(RADIUS_LG)
        .fill(bg)
        .border(1.0, fg.alpha(0.35))
        .child(icon(glyph, 18.0).color(fg))
        .child(texts)
}

/// A command (or config) in monospace, with a copy button.
fn command_block(key: &'static str, cmd: &str, copy_label: &str, p: Palette) -> El {
    let to_copy = cmd.to_owned();
    row()
        .key(key)
        .w_full()
        .pl(12.0)
        .pr(6.0)
        .py(6.0)
        .gap(10.0)
        .center_y()
        .radius(RADIUS)
        .fill(p.input_bg)
        .border(1.0, p.border_subtle)
        .child(
            text(cmd.to_owned())
                .key(format!("{key}-text"))
                .font(font::MONO_SMALL)
                .color(p.text)
                .wrap()
                .selectable(true)
                .grow(1.0)
                .min_w(0.0),
        )
        .child(
            kit::icon_button(format!("{key}-copy"), &glyphs::COPY, copy_label, p).on_press_tx(
                move |s: &mut AppState, tx| {
                    tx.copy(&to_copy);
                    s.set_toast("Copied to the clipboard", false);
                },
            ),
        )
}

/// The step's error, shaking each time a new one lands.
fn error_block(ob: &Onboarding, p: Palette) -> Option<El> {
    let err = ob.error.as_ref()?;
    Some(
        callout(
            &format!("onb-error-{}", ob.failures),
            &glyphs::ALERT,
            p.danger,
            p.danger_soft,
            err,
            None,
            None,
            p,
        )
        .sequence(Sequence::new(&SHAKE).release())
        .motion_intent(MotionIntent::JIGGLE),
    )
}

fn actions(buttons: Vec<El>, _p: Palette) -> El {
    let mut r = row().w_full().pt(6.0).gap(8.0).center_y().justify_end();
    for b in buttons {
        r = r.child(b);
    }
    r
}

fn back_button(p: Palette) -> El {
    kit::button(
        "onb-back",
        "Back",
        Some(&glyphs::CHEVRON_LEFT),
        Tone::Ghost,
        p,
    )
    .on_press(|s: &mut AppState| s.onboarding_back())
}

/// The step's main button, or its busy state while the work runs.
fn primary_button(
    key: &'static str,
    label: &str,
    glyph: Option<&'static Icon>,
    busy: Option<&'static str>,
    p: Palette,
    f: fn(&mut AppState),
) -> El {
    match busy {
        Some(b) => busy_button(key, b, true, p),
        None => kit::button(key, label, glyph, Tone::Primary, p).on_press(f),
    }
}

fn busy_button(key: &'static str, label: &str, primary: bool, p: Palette) -> El {
    let (fill, fg) = if primary {
        (p.accent.alpha(0.75), p.accent_text)
    } else {
        (p.control, p.text_secondary)
    };
    row()
        .key(key)
        .role("button")
        .label(label.to_owned())
        .busy(true)
        .h(32.0)
        .pl(10.0)
        .pr(14.0)
        .gap(7.0)
        .center()
        .radius(RADIUS)
        .fill(fill)
        .border(
            1.0,
            if primary {
                Color::TRANSPARENT
            } else {
                p.border
            },
        )
        .cursor(Cursor::Progress)
        .child(
            icon(&glyphs::REFRESH, 16.0)
                .color(fg)
                .key(format!("{key}-spinner"))
                .sequence(Sequence::new(&SPIN).repeating()),
        )
        .child(text(label.to_owned()).font(font::LABEL).color(fg))
}

fn short_fpr(fpr: &str) -> String {
    let tail = &fpr[fpr.len().saturating_sub(16)..];
    tail.as_bytes()
        .chunks(4)
        .map(|c| String::from_utf8_lossy(c).into_owned())
        .collect::<Vec<_>>()
        .join(" ")
}

// --- Field accessors ---------------------------------------------------------------------

macro_rules! accessor {
    ($name:ident, $field:ident) => {
        fn $name(s: &mut AppState) -> &mut TextEdit {
            match s.onboarding.as_deref_mut() {
                Some(ob) => &mut ob.$field,
                None => &mut s.search,
            }
        }
    };
}

accessor!(local_path, local_path);
accessor!(remote_url, remote_url);
accessor!(remote_dest, remote_dest);
accessor!(email, email);
accessor!(passphrase, passphrase);
accessor!(confirm, confirm);
