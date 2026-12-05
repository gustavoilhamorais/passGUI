//! The onboarding's animated illustrations: SMIL-animated SVGs, each a stack of single-colour
//! layers (Rune animates `currentColor` SVGs) tinted from the palette, so one picture can draw
//! in ink, brass and green. *Intro* layers trace themselves in once when the picture appears;
//! *ambient* layers loop on the shared clock and fade in once the intro has drawn.
//!
//! Every picture is a 240-unit square, in the interface icons' style: round 3-unit strokes.

use crate::ui::theme::Palette;
use rune::{AnimPlayback, Beat, Color, Easing, El, Icon, Sequence, el, icon};

/// One `currentColor` layer of a picture.
struct Layer {
    icon: &'static Icon,
    tone: Tone,
    /// Plays once from when it appears (else loops on the shared clock).
    intro: bool,
    /// Seconds before the layer fades in (ambient layers wait for the intro).
    appear: f64,
}

#[derive(Clone, Copy)]
enum Tone {
    /// Structure: outlines of devices, folders, windows.
    Line,
    /// Quiet details.
    Faint,
    /// The picture's subject.
    Brass,
    /// Pulses, rings and glows.
    Glow,
    /// An opaque surface, to hide what's behind it.
    Panel,
    Ok,
    Warn,
}

impl Tone {
    fn color(self, p: Palette) -> Color {
        match self {
            Tone::Line => p.text_muted,
            Tone::Faint => p.text_faint,
            Tone::Brass => p.accent_fg,
            Tone::Glow => p.accent,
            Tone::Panel => p.card,
            Tone::Ok => p.success,
            Tone::Warn => p.warning,
        }
    }
}

/// The pictures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Art {
    /// A vault door with passGUI's key turning into it, ripples and an orbit around it.
    Welcome,
    /// A terminal typing an install command, a progress bar, a check.
    Install,
    /// A folder with entries rising into it and a magnifier looking it over.
    Local,
    /// A laptop and a server trading packets past a shield with quantum orbits. `secure`:
    /// the shield turns green once the connection used ML-KEM, amber when it didn't.
    Remote { secure: Option<bool> },
    /// A key drawing itself beside an envelope, with a spinning ring (faster while `busy`).
    Create { busy: bool },
    /// A commit graph growing a branch and merging it, a pulse at HEAD.
    Git,
    /// A check in a circle, a burst of rays, confetti rising.
    Done,
}

impl Art {
    /// A stable name, for keys: a new picture replays its intro.
    pub fn name(self) -> &'static str {
        match self {
            Art::Welcome => "welcome",
            Art::Install => "install",
            Art::Local => "local",
            Art::Remote { .. } => "remote",
            Art::Create { .. } => "create",
            Art::Git => "git",
            Art::Done => "done",
        }
    }

    fn layers(self) -> Vec<Layer> {
        let intro = |icon, tone| Layer {
            icon,
            tone,
            intro: true,
            appear: 0.0,
        };
        let ambient = |icon, tone, appear| Layer {
            icon,
            tone,
            intro: false,
            appear,
        };
        match self {
            Art::Welcome => vec![
                ambient(&WELCOME_RIPPLES, Tone::Glow, 0.9),
                intro(&WELCOME_DOOR, Tone::Line),
                intro(&WELCOME_KEY, Tone::Brass),
                ambient(&WELCOME_ORBIT, Tone::Brass, 1.3),
            ],
            Art::Install => vec![
                intro(&INSTALL_FRAME, Tone::Line),
                ambient(&INSTALL_TYPING, Tone::Line, 0.8),
                ambient(&INSTALL_PROGRESS, Tone::Brass, 0.8),
                ambient(&INSTALL_CHECK, Tone::Ok, 0.8),
            ],
            Art::Local => vec![
                intro(&LOCAL_BACK, Tone::Line),
                intro(&LOCAL_SHEET, Tone::Panel),
                intro(&LOCAL_CARDS, Tone::Brass),
                intro(&LOCAL_FRONT_FILL, Tone::Panel),
                intro(&LOCAL_FRONT, Tone::Line),
                ambient(&LOCAL_LENS, Tone::Brass, 1.2),
            ],
            Art::Remote { secure } => vec![
                intro(&REMOTE_DEVICES, Tone::Line),
                intro(&REMOTE_TRACKS, Tone::Faint),
                ambient(&REMOTE_FLOW, Tone::Brass, 0.9),
                ambient(&REMOTE_ORBITS, Tone::Glow, 1.1),
                intro(
                    &REMOTE_SHIELD,
                    match secure {
                        Some(false) => Tone::Warn,
                        Some(true) => Tone::Ok,
                        None => Tone::Brass,
                    },
                ),
            ],
            Art::Create { busy } => vec![
                intro(&CREATE_ENVELOPE, Tone::Line),
                ambient(
                    if busy {
                        &CREATE_RING_FAST
                    } else {
                        &CREATE_RING
                    },
                    Tone::Glow,
                    if busy { 0.0 } else { 1.0 },
                ),
                intro(&CREATE_KEY, Tone::Brass),
                ambient(&CREATE_SPARKS, Tone::Brass, 1.2),
            ],
            Art::Git => vec![
                intro(&GIT_MAIN, Tone::Line),
                intro(&GIT_BRANCH, Tone::Brass),
                ambient(&GIT_PULSE, Tone::Glow, 1.4),
            ],
            Art::Done => vec![
                ambient(&DONE_RIPPLES, Tone::Ok, 0.8),
                intro(&DONE_CHECK, Tone::Ok),
                intro(&DONE_RAYS, Tone::Brass),
                ambient(&DONE_CONFETTI, Tone::Brass, 1.2),
            ],
        }
    }
}

/// An ambient layer fades in once the intro has drawn.
static APPEAR: [Beat; 2] = [
    Beat::new(0.0).opacity(0.0),
    Beat::new(0.5).opacity(1.0).easing(Easing::EASE_OUT),
];

/// `art`, `size` points square. Decorative: hidden from assistive technology.
pub fn illustration(art: Art, size: f32, p: Palette) -> El {
    let mut stack = el()
        .key(format!("art-{}", art.name()))
        .size(size, size)
        .a11y_hidden();
    for (i, layer) in art.layers().into_iter().enumerate() {
        let mut e = icon(layer.icon, size)
            .key(format!("art-{}-{i}", art.name()))
            .absolute(0.0, 0.0)
            .color(layer.tone.color(p));
        if layer.intro {
            // Under Reduce Motion an intro shows its finished drawing instead of nothing.
            e = e.icon_playback(AnimPlayback::play().once().snap_on_reduced_motion(true));
        }
        if layer.appear > 0.0 {
            e = e.sequence(Sequence::new(&APPEAR).delay(layer.appear));
        }
        stack = stack.child(e);
    }
    stack
}

// --- SVG building blocks -----------------------------------------------------------------

/// Root group: round 3-unit strokes in the layer's colour, no fill. The body is a
/// comma-separated list of string literals and the macros below, ending with a comma.
macro_rules! art {
    ($ident:ident, $name:literal, $($body:tt)*) => {
        static $ident: Icon = Icon {
            name: concat!("passgui-art-", $name),
            view: 240.0,
            body: concat!(
                r#"<g fill="none" stroke="currentColor" stroke-width="3" stroke-linecap="round" stroke-linejoin="round">"#,
                $($body)*
                "</g>"
            ),
        };
    };
}

/// Traces a shape (that has `pathLength="1" stroke-dasharray="1 1" stroke-dashoffset="1"`).
macro_rules! draw {
    ($begin:literal, $dur:literal) => {
        concat!(
            r#"<animate attributeName="stroke-dashoffset" values="1;0" keyTimes="0;1" calcMode="spline" keySplines="0.45 0 0.2 1" begin=""#,
            $begin,
            r#"s" dur=""#,
            $dur,
            r#"s" fill="freeze"/>"#
        )
    };
}

/// The attributes a traced shape starts with: fully dashed away.
macro_rules! traced {
    () => {
        r#" pathLength="1" stroke-dasharray="1 1" stroke-dashoffset="1""#
    };
}

/// Fades an element (whose `opacity` starts at 0) in.
macro_rules! fade_in {
    ($begin:literal, $dur:literal) => {
        concat!(
            r#"<animate attributeName="opacity" values="0;1" begin=""#,
            $begin,
            r#"s" dur=""#,
            $dur,
            r#"s" fill="freeze"/>"#
        )
    };
}

// --- Welcome -----------------------------------------------------------------------------

art!(
    WELCOME_RIPPLES,
    "welcome-ripples",
    r#"<circle cx="120" cy="116" r="64" fill="currentColor" fill-opacity="0.07" stroke="none"/>"#,
    r#"<circle cx="120" cy="116" r="66" stroke-width="2" stroke-opacity="0">"#,
    r#"<animate attributeName="r" values="66;114" dur="3.6s" repeatCount="indefinite"/>"#,
    r#"<animate attributeName="stroke-opacity" values="0.6;0" dur="3.6s" repeatCount="indefinite"/>"#,
    "</circle>",
    r#"<circle cx="120" cy="116" r="66" stroke-width="2" stroke-opacity="0">"#,
    r#"<animate attributeName="r" values="66;114" begin="1.8s" dur="3.6s" repeatCount="indefinite"/>"#,
    r#"<animate attributeName="stroke-opacity" values="0.6;0" begin="1.8s" dur="3.6s" repeatCount="indefinite"/>"#,
    "</circle>",
);

art!(
    WELCOME_DOOR,
    "welcome-door",
    r#"<circle cx="120" cy="116" r="64" transform="rotate(-90 120 116)""#,
    traced!(),
    ">",
    draw!("0", "0.9"),
    "</circle>",
    r#"<circle cx="120" cy="116" r="50" stroke-width="2" transform="rotate(90 120 116)""#,
    traced!(),
    ">",
    draw!("0.2", "0.8"),
    "</circle>",
    r#"<g opacity="0">"#,
    fade_in!("0.55", "0.5"),
    r#"<path d="M190 116H198M169.5 165.5L175.2 171.2M120 186V194M70.5 165.5L64.8 171.2M50 116H42M70.5 66.5L64.8 60.8M120 46V38M169.5 66.5L175.2 60.8"/>"#,
    "</g>",
);

art!(
    WELCOME_KEY,
    "welcome-key",
    // passGUI's P-key (the logo's), turning a quarter in as it draws, then filling.
    "<g>",
    r#"<animateTransform attributeName="transform" type="rotate" values="-28 120 116;5 120 116;0 120 116" keyTimes="0;0.75;1" begin="0.3s" dur="1.1s" fill="freeze"/>"#,
    r#"<g transform="translate(120 117) scale(0.25) translate(-258 -256)">"#,
    r#"<path stroke-width="12" fill="currentColor" fill-opacity="0" fill-rule="evenodd" d="M165 104H261A100 100 0 0 1 261 304H211V334H257Q265 334 265 342V356H237V378H265V400Q265 408 257 408H163L151 396V118Q151 104 165 104ZM223 204A38 38 0 1 0 299 204A38 38 0 1 0 223 204Z""#,
    traced!(),
    ">",
    draw!("0.3", "1.0"),
    r#"<animate attributeName="fill-opacity" values="0;1" begin="1.15s" dur="0.4s" fill="freeze"/>"#,
    "</path></g></g>",
);

art!(
    WELCOME_ORBIT,
    "welcome-orbit",
    "<g>",
    r#"<animateTransform attributeName="transform" type="rotate" values="0 120 116;360 120 116" dur="40s" repeatCount="indefinite"/>"#,
    r#"<circle cx="120" cy="116" r="92" stroke-width="1.5" stroke-dasharray="1.5 9" stroke-opacity="0.7"/>"#,
    "</g>",
    r#"<g fill="currentColor" stroke="none">"#,
    r#"<animateTransform attributeName="transform" type="rotate" values="0 120 116;-360 120 116" dur="10s" repeatCount="indefinite"/>"#,
    r#"<circle cx="212" cy="116" r="4"/><circle cx="28" cy="116" r="2.5"/><circle cx="120" cy="24" r="2"/>"#,
    "</g>",
    r#"<g fill="currentColor" stroke="none">"#,
    r#"<path opacity="0" d="M196 34Q196 44 206 44Q196 44 196 54Q196 44 186 44Q196 44 196 34Z"><animate attributeName="opacity" values="0;1;0" dur="2.4s" repeatCount="indefinite"/></path>"#,
    r#"<path opacity="0" d="M44 52Q44 59 51 59Q44 59 44 66Q44 59 37 59Q44 59 44 52Z"><animate attributeName="opacity" values="0;1;0" begin="0.6s" dur="2.4s" repeatCount="indefinite"/></path>"#,
    r#"<path opacity="0" d="M206 176Q206 183 213 183Q206 183 206 190Q206 183 199 183Q206 183 206 176Z"><animate attributeName="opacity" values="0;1;0" begin="1.2s" dur="2.4s" repeatCount="indefinite"/></path>"#,
    r#"<path opacity="0" d="M36 168Q36 176 44 176Q36 176 36 184Q36 176 28 176Q36 176 36 168Z"><animate attributeName="opacity" values="0;1;0" begin="1.8s" dur="2.4s" repeatCount="indefinite"/></path>"#,
    "</g>",
);

// --- Install -----------------------------------------------------------------------------

art!(
    INSTALL_FRAME,
    "install-frame",
    r#"<rect x="30" y="50" width="180" height="140" rx="14" fill="currentColor" fill-opacity="0.06""#,
    traced!(),
    ">",
    draw!("0", "0.8"),
    "</rect>",
    r#"<path d="M30 78H210""#,
    traced!(),
    ">",
    draw!("0.45", "0.4"),
    "</path>",
    r#"<g fill="currentColor" stroke="none" opacity="0">"#,
    fade_in!("0.6", "0.3"),
    r#"<circle cx="48" cy="64" r="4"/><circle cx="61" cy="64" r="4"/><circle cx="74" cy="64" r="4"/>"#,
    "</g>",
);

art!(
    INSTALL_TYPING,
    "install-typing",
    r#"<g fill="currentColor" stroke="none">"#,
    // The command types out over the first third of each 5 s run...
    r#"<rect x="68" y="98" width="0" height="8" rx="4"><animate attributeName="width" values="0;0;92;92;0" keyTimes="0;0.06;0.34;0.94;1" dur="5s" repeatCount="indefinite"/></rect>"#,
    // ...behind a blinking cursor...
    r#"<rect x="68" y="95" width="7" height="14" rx="1.5"><animate attributeName="x" values="68;68;164;164;68" keyTimes="0;0.06;0.34;0.94;1" dur="5s" repeatCount="indefinite"/><animate attributeName="opacity" values="1;0" calcMode="discrete" dur="0.9s" repeatCount="indefinite"/></rect>"#,
    // ...and the package manager's output scrolls in.
    r#"<rect x="50" y="122" width="96" height="6" rx="3" opacity="0"><animate attributeName="opacity" values="0;0;0.5;0.5;0" keyTimes="0;0.38;0.42;0.94;1" dur="5s" repeatCount="indefinite"/></rect>"#,
    r#"<rect x="50" y="135" width="128" height="6" rx="3" opacity="0"><animate attributeName="opacity" values="0;0;0.5;0.5;0" keyTimes="0;0.46;0.5;0.94;1" dur="5s" repeatCount="indefinite"/></rect>"#,
    r#"<rect x="50" y="148" width="72" height="6" rx="3" opacity="0"><animate attributeName="opacity" values="0;0;0.5;0.5;0" keyTimes="0;0.54;0.58;0.94;1" dur="5s" repeatCount="indefinite"/></rect>"#,
    "</g>",
);

art!(
    INSTALL_PROGRESS,
    "install-progress",
    r#"<path d="M48 96l8 6-8 6"/>"#,
    r#"<rect x="50" y="166" width="140" height="7" rx="3.5" fill="currentColor" fill-opacity="0.2" stroke="none"/>"#,
    r#"<rect x="50" y="166" width="0" height="7" rx="3.5" fill="currentColor" stroke="none"><animate attributeName="width" values="0;0;140;140;0" keyTimes="0;0.58;0.8;0.94;1" dur="5s" repeatCount="indefinite"/></rect>"#,
);

art!(
    INSTALL_CHECK,
    "install-check",
    r#"<g opacity="0">"#,
    r#"<animate attributeName="opacity" values="0;0;1;1;0" keyTimes="0;0.8;0.84;0.94;1" dur="5s" repeatCount="indefinite"/>"#,
    r#"<circle cx="204" cy="184" r="20" fill="currentColor" fill-opacity="0.16"><animate attributeName="r" values="0;0;23;20;20;0" keyTimes="0;0.8;0.85;0.88;0.94;1" dur="5s" repeatCount="indefinite"/></circle>"#,
    r#"<path d="M195 184l6 6 11-12" pathLength="1" stroke-dasharray="1 1" stroke-dashoffset="1"><animate attributeName="stroke-dashoffset" values="1;1;0;0;1" keyTimes="0;0.83;0.89;0.94;1" dur="5s" repeatCount="indefinite"/></path>"#,
    "</g>",
);

// --- Local -------------------------------------------------------------------------------

art!(
    LOCAL_BACK,
    "local-back",
    r#"<path d="M44 176V70a10 10 0 0 1 10-10h40l14 14h78a10 10 0 0 1 10 10v92""#,
    traced!(),
    ">",
    draw!("0", "0.8"),
    "</path>",
);

art!(
    LOCAL_SHEET,
    "local-sheet",
    // The sheet's opaque backing, rising with it, so the folder's back doesn't show through.
    r#"<g opacity="0">"#,
    r#"<animate attributeName="opacity" values="0;1" begin="0.45s" dur="0.3s" fill="freeze"/>"#,
    r#"<animateTransform attributeName="transform" type="translate" values="0 56;0 -5;0 0" keyTimes="0;0.7;1" begin="0.45s" dur="0.7s" fill="freeze"/>"#,
    r#"<rect x="64" y="46" width="112" height="96" rx="9" fill="currentColor" stroke="none"/>"#,
    "</g>",
);

art!(
    LOCAL_CARDS,
    "local-cards",
    // A sheet of entries rises out of the folder, its rows ticking in.
    r#"<g opacity="0">"#,
    r#"<animate attributeName="opacity" values="0;1" begin="0.45s" dur="0.3s" fill="freeze"/>"#,
    r#"<animateTransform attributeName="transform" type="translate" values="0 56;0 -5;0 0" keyTimes="0;0.7;1" begin="0.45s" dur="0.7s" fill="freeze"/>"#,
    r#"<rect x="64" y="46" width="112" height="96" rx="9" fill="currentColor" fill-opacity="0.12"/>"#,
    r#"<g fill="currentColor" stroke="none"><circle cx="81" cy="66" r="4"/><circle cx="81" cy="86" r="4"/><circle cx="81" cy="106" r="4"/></g>"#,
    r#"<path d="M94 66H152" pathLength="1" stroke-dasharray="1 1" stroke-dashoffset="1"><animate attributeName="stroke-dashoffset" values="1;0" begin="0.95s" dur="0.35s" fill="freeze"/></path>"#,
    r#"<path d="M94 86H140" pathLength="1" stroke-dasharray="1 1" stroke-dashoffset="1"><animate attributeName="stroke-dashoffset" values="1;0" begin="1.08s" dur="0.35s" fill="freeze"/></path>"#,
    r#"<path d="M94 106H158" pathLength="1" stroke-dasharray="1 1" stroke-dashoffset="1"><animate attributeName="stroke-dashoffset" values="1;0" begin="1.21s" dur="0.35s" fill="freeze"/></path>"#,
    "</g>",
);

art!(
    LOCAL_FRONT_FILL,
    "local-front-fill",
    r#"<path opacity="0" fill="currentColor" stroke="none" d="M36 118h168l-8 62a10 10 0 0 1-10 9H54a10 10 0 0 1-10-9Z">"#,
    fade_in!("0.3", "0.3"),
    "</path>",
);

art!(
    LOCAL_FRONT,
    "local-front",
    r#"<path d="M36 118h168l-8 62a10 10 0 0 1-10 9H54a10 10 0 0 1-10-9Z""#,
    traced!(),
    ">",
    draw!("0.25", "0.8"),
    "</path>",
    r#"<path d="M104 150h32" opacity="0">"#,
    fade_in!("0.9", "0.3"),
    "</path>",
);

art!(
    LOCAL_LENS,
    "local-lens",
    "<g>",
    r#"<animateTransform attributeName="transform" type="translate" values="0 0;-64 20;-30 34;0 0" keyTimes="0;0.35;0.7;1" calcMode="spline" keySplines="0.45 0 0.55 1;0.45 0 0.55 1;0.45 0 0.55 1" dur="6s" repeatCount="indefinite"/>"#,
    r#"<circle cx="168" cy="72" r="22" fill="currentColor" fill-opacity="0.1"/>"#,
    r#"<path d="M184 88l18 18" stroke-width="6"/>"#,
    r#"<path d="M156 64a14 14 0 0 1 10-6" stroke-width="2.5" stroke-opacity="0.7"/>"#,
    r#"<path fill="currentColor" stroke="none" opacity="0" d="M168 62Q168 72 178 72Q168 72 168 82Q168 72 158 72Q168 72 168 62Z"><animate attributeName="opacity" values="0;0;1;0;0" keyTimes="0;0.3;0.38;0.48;1" dur="6s" repeatCount="indefinite"/></path>"#,
    "</g>",
);

// --- Remote ------------------------------------------------------------------------------

art!(
    REMOTE_DEVICES,
    "remote-devices",
    // A laptop...
    r#"<rect x="18" y="126" width="68" height="44" rx="6" fill="currentColor" fill-opacity="0.06""#,
    traced!(),
    ">",
    draw!("0", "0.7"),
    "</rect>",
    r#"<path d="M10 176H94L88 184H16Z""#,
    traced!(),
    ">",
    draw!("0.35", "0.4"),
    "</path>",
    r#"<path d="M30 140l6 5-6 5M42 150h14" stroke-width="2.5" opacity="0">"#,
    fade_in!("0.7", "0.3"),
    "</path>",
    // ...and a server.
    r#"<rect x="156" y="96" width="66" height="88" rx="8" fill="currentColor" fill-opacity="0.06""#,
    traced!(),
    ">",
    draw!("0.15", "0.7"),
    "</rect>",
    r#"<path d="M156 125H222M156 155H222" opacity="0">"#,
    fade_in!("0.6", "0.3"),
    "</path>",
    r#"<path d="M184 111H208M184 140H208M184 170H208" stroke-width="2.5" opacity="0">"#,
    fade_in!("0.7", "0.3"),
    "</path>",
    r#"<g fill="currentColor" stroke="none" opacity="0">"#,
    fade_in!("0.8", "0.3"),
    r#"<circle cx="170" cy="111" r="3"/><circle cx="170" cy="140" r="3"/><circle cx="170" cy="170" r="3"/>"#,
    "</g>",
);

art!(
    REMOTE_TRACKS,
    "remote-tracks",
    r#"<path d="M88 124C98 70 146 62 158 100" stroke-width="2""#,
    traced!(),
    ">",
    draw!("0.5", "0.6"),
    "</path>",
    r#"<path d="M158 180C144 214 104 214 92 186" stroke-width="2""#,
    traced!(),
    ">",
    draw!("0.6", "0.6"),
    "</path>",
);

art!(
    REMOTE_FLOW,
    "remote-flow",
    // Packets flow out over the top arc and back under the bottom one.
    r#"<path d="M88 124C98 70 146 62 158 100" stroke-dasharray="6 14"><animate attributeName="stroke-dashoffset" values="0;-40" dur="1.1s" repeatCount="indefinite"/></path>"#,
    r#"<path d="M158 180C144 214 104 214 92 186" stroke-dasharray="6 14"><animate attributeName="stroke-dashoffset" values="0;-40" dur="1.1s" repeatCount="indefinite"/></path>"#,
);

art!(
    REMOTE_ORBITS,
    "remote-orbits",
    // Two electron orbits about the shield: the "quantum" in post-quantum.
    r#"<g stroke-width="1.5">"#,
    "<g>",
    r#"<animateTransform attributeName="transform" type="rotate" values="0 121 138;360 121 138" dur="6s" repeatCount="indefinite"/>"#,
    r#"<ellipse cx="121" cy="138" rx="36" ry="12" stroke-opacity="0.65"/><circle cx="157" cy="138" r="3.5" fill="currentColor" stroke="none"/>"#,
    "</g>",
    r#"<g transform="rotate(60 121 138)"><g>"#,
    r#"<animateTransform attributeName="transform" type="rotate" values="0 121 138;-360 121 138" dur="8s" repeatCount="indefinite"/>"#,
    r#"<ellipse cx="121" cy="138" rx="36" ry="12" stroke-opacity="0.65"/><circle cx="85" cy="138" r="3" fill="currentColor" stroke="none"/>"#,
    "</g></g>",
    "</g>",
);

art!(
    REMOTE_SHIELD,
    "remote-shield",
    r#"<path d="M121 112L141 120V136C141 148 132 155 121 160C110 155 101 148 101 136V120Z" fill="currentColor" fill-opacity="0.16""#,
    traced!(),
    ">",
    draw!("0.55", "0.7"),
    "</path>",
    r#"<g opacity="0" stroke-width="2.5">"#,
    fade_in!("1.05", "0.3"),
    r#"<path d="M115 134v-4a6 6 0 0 1 12 0v4"/><rect x="112" y="134" width="18" height="13" rx="3" fill="currentColor" fill-opacity="0.35"/>"#,
    "</g>",
);

// --- Create ------------------------------------------------------------------------------

art!(
    CREATE_ENVELOPE,
    "create-envelope",
    r#"<rect x="26" y="146" width="72" height="50" rx="8" fill="currentColor" fill-opacity="0.06""#,
    traced!(),
    ">",
    draw!("0", "0.7"),
    "</rect>",
    r#"<path d="M30 152l32 24 32-24""#,
    traced!(),
    ">",
    draw!("0.4", "0.5"),
    "</path>",
);

art!(
    CREATE_RING,
    "create-ring",
    "<g>",
    r#"<animateTransform attributeName="transform" type="rotate" values="0 98 88;360 98 88" dur="14s" repeatCount="indefinite"/>"#,
    r#"<circle cx="98" cy="88" r="46" stroke-width="2" stroke-dasharray="5 11"/>"#,
    "</g>",
    "<g>",
    r#"<animateTransform attributeName="transform" type="rotate" values="0 98 88;-360 98 88" dur="24s" repeatCount="indefinite"/>"#,
    r#"<circle cx="98" cy="88" r="58" stroke-width="1.5" stroke-dasharray="1.5 9" stroke-opacity="0.6"/>"#,
    "</g>",
);

art!(
    CREATE_RING_FAST,
    "create-ring-fast",
    "<g>",
    r#"<animateTransform attributeName="transform" type="rotate" values="0 98 88;360 98 88" dur="1.4s" repeatCount="indefinite"/>"#,
    r#"<circle cx="98" cy="88" r="46" stroke-width="3" stroke-dasharray="40 250"/>"#,
    "</g>",
    "<g>",
    r#"<animateTransform attributeName="transform" type="rotate" values="0 98 88;-360 98 88" dur="3s" repeatCount="indefinite"/>"#,
    r#"<circle cx="98" cy="88" r="58" stroke-width="1.5" stroke-dasharray="1.5 9" stroke-opacity="0.6"/>"#,
    "</g>",
);

art!(
    CREATE_KEY,
    "create-key",
    r#"<circle cx="98" cy="88" r="30" fill="currentColor" fill-opacity="0" transform="rotate(-135 98 88)""#,
    traced!(),
    ">",
    draw!("0.1", "0.7"),
    r#"<animate attributeName="fill-opacity" values="0;0.16" begin="0.8s" dur="0.4s" fill="freeze"/>"#,
    "</circle>",
    r#"<circle cx="98" cy="88" r="9""#,
    traced!(),
    ">",
    draw!("0.5", "0.4"),
    "</circle>",
    r#"<path d="M119 109L200 190""#,
    traced!(),
    ">",
    draw!("0.6", "0.55"),
    "</path>",
    r#"<path d="M166 156l13-13M184 174l10-10""#,
    traced!(),
    ">",
    draw!("1.05", "0.35"),
    "</path>",
);

art!(
    CREATE_SPARKS,
    "create-sparks",
    r#"<g fill="currentColor" stroke="none">"#,
    r#"<path opacity="0" d="M178 40Q178 52 190 52Q178 52 178 64Q178 52 166 52Q178 52 178 40Z"><animate attributeName="opacity" values="0;1;0" dur="2.2s" repeatCount="indefinite"/></path>"#,
    r#"<path opacity="0" d="M212 96Q212 104 220 104Q212 104 212 112Q212 104 204 104Q212 104 212 96Z"><animate attributeName="opacity" values="0;1;0" begin="0.7s" dur="2.2s" repeatCount="indefinite"/></path>"#,
    r#"<path opacity="0" d="M40 54Q40 61 47 61Q40 61 40 68Q40 61 33 61Q40 61 40 54Z"><animate attributeName="opacity" values="0;1;0" begin="1.4s" dur="2.2s" repeatCount="indefinite"/></path>"#,
    r#"<circle cx="150" cy="200" r="0"><animate attributeName="r" values="0;3.5;0" begin="0.3s" dur="1.8s" repeatCount="indefinite"/></circle>"#,
    r#"<circle cx="134" cy="36" r="0"><animate attributeName="r" values="0;3;0" begin="1.1s" dur="1.8s" repeatCount="indefinite"/></circle>"#,
    "</g>",
);

// --- Git ---------------------------------------------------------------------------------

art!(
    GIT_MAIN,
    "git-main",
    r#"<path d="M88 214V193M88 175V149M88 131V105M88 87V61M88 43V26""#,
    traced!(),
    ">",
    draw!("0", "0.9"),
    "</path>",
    r#"<g fill="currentColor" fill-opacity="0.18">"#,
    r#"<circle cx="88" cy="184" r="0"><animate attributeName="r" values="0;11;9" keyTimes="0;0.6;1" begin="0.15s" dur="0.4s" fill="freeze"/></circle>"#,
    r#"<circle cx="88" cy="140" r="0"><animate attributeName="r" values="0;11;9" keyTimes="0;0.6;1" begin="0.35s" dur="0.4s" fill="freeze"/></circle>"#,
    r#"<circle cx="88" cy="96" r="0"><animate attributeName="r" values="0;11;9" keyTimes="0;0.6;1" begin="0.55s" dur="0.4s" fill="freeze"/></circle>"#,
    r#"<circle cx="88" cy="52" r="0"><animate attributeName="r" values="0;11;9" keyTimes="0;0.6;1" begin="1.5s" dur="0.4s" fill="freeze"/></circle>"#,
    "</g>",
);

art!(
    GIT_BRANCH,
    "git-branch",
    // A branch leaves at the second commit, gains two of its own, and merges back.
    r#"<path d="M97 184H128C146 184 152 178 152 172M152 154V136M152 118C152 104 146 96 128 96H97""#,
    traced!(),
    ">",
    draw!("0.6", "0.9"),
    "</path>",
    r#"<g fill="currentColor" fill-opacity="0.2">"#,
    r#"<circle cx="152" cy="163" r="0"><animate attributeName="r" values="0;11;9" keyTimes="0;0.6;1" begin="0.85s" dur="0.4s" fill="freeze"/></circle>"#,
    r#"<circle cx="152" cy="127" r="0"><animate attributeName="r" values="0;11;9" keyTimes="0;0.6;1" begin="1.15s" dur="0.4s" fill="freeze"/></circle>"#,
    "</g>",
    // HEAD's tag.
    r#"<path opacity="0" d="M106 44H136L144 52L136 60H106A4 4 0 0 1 102 56V48A4 4 0 0 1 106 44Z" fill="currentColor" fill-opacity="0.16">"#,
    fade_in!("1.7", "0.3"),
    "</path>",
);

art!(
    GIT_PULSE,
    "git-pulse",
    r#"<circle cx="88" cy="52" r="9" stroke-width="2" stroke-opacity="0"><animate attributeName="r" values="9;24" dur="2.2s" repeatCount="indefinite"/><animate attributeName="stroke-opacity" values="0.8;0" dur="2.2s" repeatCount="indefinite"/></circle>"#,
    // A change travels up the history to HEAD.
    r#"<circle cx="88" cy="214" r="3.5" fill="currentColor" stroke="none" opacity="0"><animate attributeName="cy" values="214;62" dur="3.3s" repeatCount="indefinite"/><animate attributeName="opacity" values="0;1;1;0" keyTimes="0;0.15;0.85;1" dur="3.3s" repeatCount="indefinite"/></circle>"#,
);

// --- Done --------------------------------------------------------------------------------

art!(
    DONE_RIPPLES,
    "done-ripples",
    r#"<circle cx="120" cy="112" r="50" stroke-width="2" stroke-opacity="0"><animate attributeName="r" values="50;92" dur="3s" repeatCount="indefinite"/><animate attributeName="stroke-opacity" values="0.5;0" dur="3s" repeatCount="indefinite"/></circle>"#,
    r#"<circle cx="120" cy="112" r="50" stroke-width="2" stroke-opacity="0"><animate attributeName="r" values="50;92" begin="1.5s" dur="3s" repeatCount="indefinite"/><animate attributeName="stroke-opacity" values="0.5;0" begin="1.5s" dur="3s" repeatCount="indefinite"/></circle>"#,
);

art!(
    DONE_CHECK,
    "done-check",
    r#"<circle cx="120" cy="112" r="50" stroke-width="3.5" fill="currentColor" fill-opacity="0" transform="rotate(-90 120 112)""#,
    traced!(),
    ">",
    draw!("0", "0.7"),
    r#"<animate attributeName="fill-opacity" values="0;0.14" begin="0.6s" dur="0.4s" fill="freeze"/>"#,
    "</circle>",
    r#"<path d="M97 113L113 129L145 96" stroke-width="6""#,
    traced!(),
    ">",
    draw!("0.55", "0.45"),
    "</path>",
);

/// One burst ray: traces out from the circle, then away.
macro_rules! ray {
    ($d:literal) => {
        concat!(
            r#"<path d=""#,
            $d,
            r#"" pathLength="1" stroke-dasharray="1 1" stroke-dashoffset="1"><animate attributeName="stroke-dashoffset" values="1;0;-1" keyTimes="0;0.45;1" begin="0.9s" dur="0.7s" fill="freeze"/></path>"#
        )
    };
}

art!(
    DONE_RAYS,
    "done-rays",
    ray!("M177.3 135.7L195.8 143.4"),
    ray!("M143.7 169.3L151.4 187.8"),
    ray!("M96.3 169.3L88.6 187.8"),
    ray!("M62.7 135.7L44.2 143.4"),
    ray!("M62.7 88.3L44.2 80.6"),
    ray!("M96.3 54.7L88.6 36.2"),
    ray!("M143.7 54.7L151.4 36.2"),
    ray!("M177.3 88.3L195.8 80.6"),
);

/// One piece of confetti rising and fading.
macro_rules! confetti {
    ($x:literal, $r:literal, $begin:literal, $dur:literal) => {
        concat!(
            r#"<circle cx=""#,
            $x,
            r#"" cy="210" r=""#,
            $r,
            r#"" opacity="0"><animate attributeName="cy" values="214;150" begin=""#,
            $begin,
            r#"s" dur=""#,
            $dur,
            r#"s" repeatCount="indefinite"/><animate attributeName="opacity" values="0;1;0" begin=""#,
            $begin,
            r#"s" dur=""#,
            $dur,
            r#"s" repeatCount="indefinite"/></circle>"#
        )
    };
}

art!(
    DONE_CONFETTI,
    "done-confetti",
    r#"<g fill="currentColor" stroke="none">"#,
    confetti!("58", "3", "0", "3.4"),
    confetti!("92", "2.5", "1.1", "3.9"),
    confetti!("148", "3.5", "0.5", "3.6"),
    confetti!("186", "2.5", "1.7", "4.2"),
    confetti!("72", "2", "2.3", "3.2"),
    confetti!("168", "2", "2.8", "3.8"),
    "</g>",
);
