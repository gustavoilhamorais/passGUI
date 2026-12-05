// The app's onboarding illustrations (src/ui/illustrations.rs), ported verbatim to SVG strings:
// same paths, SMIL timings and pathLength tracing. Owner: how (spec §7.3).
//
//   renderArt(name, opts) -> '<svg class="art art--<name>" viewBox="0 0 240 240" …>'
//   name: 'welcome' | 'install' | 'local' | 'remote' | 'create' | 'git' | 'done'
//   opts: { secure: true|false|null (remote), busy: bool (create), className: extra classes }
//
// Each picture is a 240-unit square: one <g> per layer, round 3-unit strokes in `currentColor`.
// A layer's colour comes from its tone class (.t-line, .t-faint, .t-brass, .t-glow, .t-panel,
// .t-ok, .t-warn); TONE_VARS maps them to the page's mood variables. *Intro* layers trace in once
// from the start of the SVG timeline; *ambient* layers loop and fade in after `appear` seconds
// (in the app that fade is a Rune sequence; here it is SMIL too, so the whole picture replays
// with svg.setCurrentTime(0)). The root carries data-poster: a time (s) whose frame shows the
// finished drawing, for reduced motion (svg.pauseAnimations(); svg.setCurrentTime(poster)).

export const TONE_VARS = {
  line: 'var(--muted)', faint: 'var(--on-ink-faint)', brass: 'var(--accent-fg)', glow: 'var(--brass)',
  panel: 'var(--card)', ok: 'var(--ok)', warn: 'var(--warn)',
};

// ---- SVG building blocks (the Rust macros) --------------------------------------------------
const TRACED = ' pathLength="1" stroke-dasharray="1 1" stroke-dashoffset="1"';
const draw = (b, d) => `<animate attributeName="stroke-dashoffset" values="1;0" keyTimes="0;1" calcMode="spline" keySplines="0.45 0 0.2 1" begin="${b}s" dur="${d}s" fill="freeze"/>`;
const fadeIn = (b, d) => `<animate attributeName="opacity" values="0;1" begin="${b}s" dur="${d}s" fill="freeze"/>`;
const root = (body) => `<g fill="none" stroke="currentColor" stroke-width="3" stroke-linecap="round" stroke-linejoin="round">${body}</g>`;
const sparkle = (d, begin, dur) => `<path opacity="0" d="${d}"><animate attributeName="opacity" values="0;1;0"${begin ? ` begin="${begin}s"` : ''} dur="${dur}s" repeatCount="indefinite"/></path>`;
const PKEY = 'M165 104H261A100 100 0 0 1 261 304H211V334H257Q265 334 265 342V356H237V378H265V400Q265 408 257 408H163L151 396V118Q151 104 165 104ZM223 204A38 38 0 1 0 299 204A38 38 0 1 0 223 204Z';

// ---- Welcome --------------------------------------------------------------------------------
const WELCOME_RIPPLES = '<circle cx="120" cy="116" r="64" fill="currentColor" fill-opacity="0.07" stroke="none"/>'
  + '<circle cx="120" cy="116" r="66" stroke-width="2" stroke-opacity="0"><animate attributeName="r" values="66;114" dur="3.6s" repeatCount="indefinite"/><animate attributeName="stroke-opacity" values="0.6;0" dur="3.6s" repeatCount="indefinite"/></circle>'
  + '<circle cx="120" cy="116" r="66" stroke-width="2" stroke-opacity="0"><animate attributeName="r" values="66;114" begin="1.8s" dur="3.6s" repeatCount="indefinite"/><animate attributeName="stroke-opacity" values="0.6;0" begin="1.8s" dur="3.6s" repeatCount="indefinite"/></circle>';
const WELCOME_DOOR = `<circle cx="120" cy="116" r="64" transform="rotate(-90 120 116)"${TRACED}>${draw(0, 0.9)}</circle>`
  + `<circle cx="120" cy="116" r="50" stroke-width="2" transform="rotate(90 120 116)"${TRACED}>${draw(0.2, 0.8)}</circle>`
  + `<g opacity="0">${fadeIn(0.55, 0.5)}<path d="M190 116H198M169.5 165.5L175.2 171.2M120 186V194M70.5 165.5L64.8 171.2M50 116H42M70.5 66.5L64.8 60.8M120 46V38M169.5 66.5L175.2 60.8"/></g>`;
// passGUI's P-key (the logo's), turning a quarter in as it draws, then filling.
const WELCOME_KEY = '<g><animateTransform attributeName="transform" type="rotate" values="-28 120 116;5 120 116;0 120 116" keyTimes="0;0.75;1" begin="0.3s" dur="1.1s" fill="freeze"/>'
  + `<g transform="translate(120 117) scale(0.25) translate(-258 -256)"><path stroke-width="12" fill="currentColor" fill-opacity="0" fill-rule="evenodd" d="${PKEY}"${TRACED}>${draw(0.3, 1.0)}`
  + '<animate attributeName="fill-opacity" values="0;1" begin="1.15s" dur="0.4s" fill="freeze"/></path></g></g>';
const WELCOME_ORBIT = '<g><animateTransform attributeName="transform" type="rotate" values="0 120 116;360 120 116" dur="40s" repeatCount="indefinite"/>'
  + '<circle cx="120" cy="116" r="92" stroke-width="1.5" stroke-dasharray="1.5 9" stroke-opacity="0.7"/></g>'
  + '<g fill="currentColor" stroke="none"><animateTransform attributeName="transform" type="rotate" values="0 120 116;-360 120 116" dur="10s" repeatCount="indefinite"/>'
  + '<circle cx="212" cy="116" r="4"/><circle cx="28" cy="116" r="2.5"/><circle cx="120" cy="24" r="2"/></g>'
  + '<g fill="currentColor" stroke="none">'
  + sparkle('M196 34Q196 44 206 44Q196 44 196 54Q196 44 186 44Q196 44 196 34Z', 0, 2.4)
  + sparkle('M44 52Q44 59 51 59Q44 59 44 66Q44 59 37 59Q44 59 44 52Z', 0.6, 2.4)
  + sparkle('M206 176Q206 183 213 183Q206 183 206 190Q206 183 199 183Q206 183 206 176Z', 1.2, 2.4)
  + sparkle('M36 168Q36 176 44 176Q36 176 36 184Q36 176 28 176Q36 176 36 168Z', 1.8, 2.4)
  + '</g>';

// ---- Install --------------------------------------------------------------------------------
const INSTALL_FRAME = `<rect x="30" y="50" width="180" height="140" rx="14" fill="currentColor" fill-opacity="0.06"${TRACED}>${draw(0, 0.8)}</rect>`
  + `<path d="M30 78H210"${TRACED}>${draw(0.45, 0.4)}</path>`
  + `<g fill="currentColor" stroke="none" opacity="0">${fadeIn(0.6, 0.3)}<circle cx="48" cy="64" r="4"/><circle cx="61" cy="64" r="4"/><circle cx="74" cy="64" r="4"/></g>`;
const INSTALL_TYPING = '<g fill="currentColor" stroke="none">'
  // The command types out over the first third of each 5 s run...
  + '<rect x="68" y="98" width="0" height="8" rx="4"><animate attributeName="width" values="0;0;92;92;0" keyTimes="0;0.06;0.34;0.94;1" dur="5s" repeatCount="indefinite"/></rect>'
  // ...behind a blinking cursor...
  + '<rect x="68" y="95" width="7" height="14" rx="1.5"><animate attributeName="x" values="68;68;164;164;68" keyTimes="0;0.06;0.34;0.94;1" dur="5s" repeatCount="indefinite"/><animate attributeName="opacity" values="1;0" calcMode="discrete" dur="0.9s" repeatCount="indefinite"/></rect>'
  // ...and the package manager's output scrolls in.
  + '<rect x="50" y="122" width="96" height="6" rx="3" opacity="0"><animate attributeName="opacity" values="0;0;0.5;0.5;0" keyTimes="0;0.38;0.42;0.94;1" dur="5s" repeatCount="indefinite"/></rect>'
  + '<rect x="50" y="135" width="128" height="6" rx="3" opacity="0"><animate attributeName="opacity" values="0;0;0.5;0.5;0" keyTimes="0;0.46;0.5;0.94;1" dur="5s" repeatCount="indefinite"/></rect>'
  + '<rect x="50" y="148" width="72" height="6" rx="3" opacity="0"><animate attributeName="opacity" values="0;0;0.5;0.5;0" keyTimes="0;0.54;0.58;0.94;1" dur="5s" repeatCount="indefinite"/></rect>'
  + '</g>';
const INSTALL_PROGRESS = '<path d="M48 96l8 6-8 6"/>'
  + '<rect x="50" y="166" width="140" height="7" rx="3.5" fill="currentColor" fill-opacity="0.2" stroke="none"/>'
  + '<rect x="50" y="166" width="0" height="7" rx="3.5" fill="currentColor" stroke="none"><animate attributeName="width" values="0;0;140;140;0" keyTimes="0;0.58;0.8;0.94;1" dur="5s" repeatCount="indefinite"/></rect>';
const INSTALL_CHECK = '<g opacity="0"><animate attributeName="opacity" values="0;0;1;1;0" keyTimes="0;0.8;0.84;0.94;1" dur="5s" repeatCount="indefinite"/>'
  + '<circle cx="204" cy="184" r="20" fill="currentColor" fill-opacity="0.16"><animate attributeName="r" values="0;0;23;20;20;0" keyTimes="0;0.8;0.85;0.88;0.94;1" dur="5s" repeatCount="indefinite"/></circle>'
  + `<path d="M195 184l6 6 11-12"${TRACED}><animate attributeName="stroke-dashoffset" values="1;1;0;0;1" keyTimes="0;0.83;0.89;0.94;1" dur="5s" repeatCount="indefinite"/></path>`
  + '</g>';

// ---- Local ----------------------------------------------------------------------------------
const RISE = '<animate attributeName="opacity" values="0;1" begin="0.45s" dur="0.3s" fill="freeze"/>'
  + '<animateTransform attributeName="transform" type="translate" values="0 56;0 -5;0 0" keyTimes="0;0.7;1" begin="0.45s" dur="0.7s" fill="freeze"/>';
const tick = (d, b) => `<path d="${d}"${TRACED}><animate attributeName="stroke-dashoffset" values="1;0" begin="${b}s" dur="0.35s" fill="freeze"/></path>`;
const LOCAL_BACK = `<path d="M44 176V70a10 10 0 0 1 10-10h40l14 14h78a10 10 0 0 1 10 10v92"${TRACED}>${draw(0, 0.8)}</path>`;
// The sheet's opaque backing, rising with it, so the folder's back doesn't show through.
const LOCAL_SHEET = `<g opacity="0">${RISE}<rect x="64" y="46" width="112" height="96" rx="9" fill="currentColor" stroke="none"/></g>`;
// A sheet of entries rises out of the folder, its rows ticking in.
const LOCAL_CARDS = `<g opacity="0">${RISE}<rect x="64" y="46" width="112" height="96" rx="9" fill="currentColor" fill-opacity="0.12"/>`
  + '<g fill="currentColor" stroke="none"><circle cx="81" cy="66" r="4"/><circle cx="81" cy="86" r="4"/><circle cx="81" cy="106" r="4"/></g>'
  + tick('M94 66H152', 0.95) + tick('M94 86H140', 1.08) + tick('M94 106H158', 1.21) + '</g>';
const LOCAL_FRONT_FILL = `<path opacity="0" fill="currentColor" stroke="none" d="M36 118h168l-8 62a10 10 0 0 1-10 9H54a10 10 0 0 1-10-9Z">${fadeIn(0.3, 0.3)}</path>`;
const LOCAL_FRONT = `<path d="M36 118h168l-8 62a10 10 0 0 1-10 9H54a10 10 0 0 1-10-9Z"${TRACED}>${draw(0.25, 0.8)}</path>`
  + `<path d="M104 150h32" opacity="0">${fadeIn(0.9, 0.3)}</path>`;
const LOCAL_LENS = '<g><animateTransform attributeName="transform" type="translate" values="0 0;-64 20;-30 34;0 0" keyTimes="0;0.35;0.7;1" calcMode="spline" keySplines="0.45 0 0.55 1;0.45 0 0.55 1;0.45 0 0.55 1" dur="6s" repeatCount="indefinite"/>'
  + '<circle cx="168" cy="72" r="22" fill="currentColor" fill-opacity="0.1"/>'
  + '<path d="M184 88l18 18" stroke-width="6"/>'
  + '<path d="M156 64a14 14 0 0 1 10-6" stroke-width="2.5" stroke-opacity="0.7"/>'
  + '<path fill="currentColor" stroke="none" opacity="0" d="M168 62Q168 72 178 72Q168 72 168 82Q168 72 158 72Q168 72 168 62Z"><animate attributeName="opacity" values="0;0;1;0;0" keyTimes="0;0.3;0.38;0.48;1" dur="6s" repeatCount="indefinite"/></path>'
  + '</g>';

// ---- Remote ---------------------------------------------------------------------------------
const REMOTE_DEVICES =
  // A laptop...
  `<rect x="18" y="126" width="68" height="44" rx="6" fill="currentColor" fill-opacity="0.06"${TRACED}>${draw(0, 0.7)}</rect>`
  + `<path d="M10 176H94L88 184H16Z"${TRACED}>${draw(0.35, 0.4)}</path>`
  + `<path d="M30 140l6 5-6 5M42 150h14" stroke-width="2.5" opacity="0">${fadeIn(0.7, 0.3)}</path>`
  // ...and a server.
  + `<rect x="156" y="96" width="66" height="88" rx="8" fill="currentColor" fill-opacity="0.06"${TRACED}>${draw(0.15, 0.7)}</rect>`
  + `<path d="M156 125H222M156 155H222" opacity="0">${fadeIn(0.6, 0.3)}</path>`
  + `<path d="M184 111H208M184 140H208M184 170H208" stroke-width="2.5" opacity="0">${fadeIn(0.7, 0.3)}</path>`
  + `<g fill="currentColor" stroke="none" opacity="0">${fadeIn(0.8, 0.3)}<circle cx="170" cy="111" r="3"/><circle cx="170" cy="140" r="3"/><circle cx="170" cy="170" r="3"/></g>`;
const REMOTE_TRACKS = `<path d="M88 124C98 70 146 62 158 100" stroke-width="2"${TRACED}>${draw(0.5, 0.6)}</path>`
  + `<path d="M158 180C144 214 104 214 92 186" stroke-width="2"${TRACED}>${draw(0.6, 0.6)}</path>`;
// Packets flow out over the top arc and back under the bottom one.
const REMOTE_FLOW = '<path d="M88 124C98 70 146 62 158 100" stroke-dasharray="6 14"><animate attributeName="stroke-dashoffset" values="0;-40" dur="1.1s" repeatCount="indefinite"/></path>'
  + '<path d="M158 180C144 214 104 214 92 186" stroke-dasharray="6 14"><animate attributeName="stroke-dashoffset" values="0;-40" dur="1.1s" repeatCount="indefinite"/></path>';
// Two electron orbits about the shield: the "quantum" in post-quantum.
const REMOTE_ORBITS = '<g stroke-width="1.5"><g><animateTransform attributeName="transform" type="rotate" values="0 121 138;360 121 138" dur="6s" repeatCount="indefinite"/>'
  + '<ellipse cx="121" cy="138" rx="36" ry="12" stroke-opacity="0.65"/><circle cx="157" cy="138" r="3.5" fill="currentColor" stroke="none"/></g>'
  + '<g transform="rotate(60 121 138)"><g><animateTransform attributeName="transform" type="rotate" values="0 121 138;-360 121 138" dur="8s" repeatCount="indefinite"/>'
  + '<ellipse cx="121" cy="138" rx="36" ry="12" stroke-opacity="0.65"/><circle cx="85" cy="138" r="3" fill="currentColor" stroke="none"/></g></g></g>';
const REMOTE_SHIELD = `<path d="M121 112L141 120V136C141 148 132 155 121 160C110 155 101 148 101 136V120Z" fill="currentColor" fill-opacity="0.16"${TRACED}>${draw(0.55, 0.7)}</path>`
  + `<g opacity="0" stroke-width="2.5">${fadeIn(1.05, 0.3)}<path d="M115 134v-4a6 6 0 0 1 12 0v4"/><rect x="112" y="134" width="18" height="13" rx="3" fill="currentColor" fill-opacity="0.35"/></g>`;

// ---- Create ---------------------------------------------------------------------------------
const CREATE_ENVELOPE = `<rect x="26" y="146" width="72" height="50" rx="8" fill="currentColor" fill-opacity="0.06"${TRACED}>${draw(0, 0.7)}</rect>`
  + `<path d="M30 152l32 24 32-24"${TRACED}>${draw(0.4, 0.5)}</path>`;
const spin = (dur, dir) => `<animateTransform attributeName="transform" type="rotate" values="0 98 88;${dir}360 98 88" dur="${dur}s" repeatCount="indefinite"/>`;
const CREATE_RING = `<g>${spin(14, '')}<circle cx="98" cy="88" r="46" stroke-width="2" stroke-dasharray="5 11"/></g>`
  + `<g>${spin(24, '-')}<circle cx="98" cy="88" r="58" stroke-width="1.5" stroke-dasharray="1.5 9" stroke-opacity="0.6"/></g>`;
const CREATE_RING_FAST = `<g>${spin(1.4, '')}<circle cx="98" cy="88" r="46" stroke-width="3" stroke-dasharray="40 250"/></g>`
  + `<g>${spin(3, '-')}<circle cx="98" cy="88" r="58" stroke-width="1.5" stroke-dasharray="1.5 9" stroke-opacity="0.6"/></g>`;
const CREATE_KEY = `<circle cx="98" cy="88" r="30" fill="currentColor" fill-opacity="0" transform="rotate(-135 98 88)"${TRACED}>${draw(0.1, 0.7)}`
  + '<animate attributeName="fill-opacity" values="0;0.16" begin="0.8s" dur="0.4s" fill="freeze"/></circle>'
  + `<circle cx="98" cy="88" r="9"${TRACED}>${draw(0.5, 0.4)}</circle>`
  + `<path d="M119 109L200 190"${TRACED}>${draw(0.6, 0.55)}</path>`
  + `<path d="M166 156l13-13M184 174l10-10"${TRACED}>${draw(1.05, 0.35)}</path>`;
const CREATE_SPARKS = '<g fill="currentColor" stroke="none">'
  + sparkle('M178 40Q178 52 190 52Q178 52 178 64Q178 52 166 52Q178 52 178 40Z', 0, 2.2)
  + sparkle('M212 96Q212 104 220 104Q212 104 212 112Q212 104 204 104Q212 104 212 96Z', 0.7, 2.2)
  + sparkle('M40 54Q40 61 47 61Q40 61 40 68Q40 61 33 61Q40 61 40 54Z', 1.4, 2.2)
  + '<circle cx="150" cy="200" r="0"><animate attributeName="r" values="0;3.5;0" begin="0.3s" dur="1.8s" repeatCount="indefinite"/></circle>'
  + '<circle cx="134" cy="36" r="0"><animate attributeName="r" values="0;3;0" begin="1.1s" dur="1.8s" repeatCount="indefinite"/></circle>'
  + '</g>';

// ---- Git ------------------------------------------------------------------------------------
const commit = (cx, cy, b) => `<circle cx="${cx}" cy="${cy}" r="0"><animate attributeName="r" values="0;11;9" keyTimes="0;0.6;1" begin="${b}s" dur="0.4s" fill="freeze"/></circle>`;
const GIT_MAIN = `<path d="M88 214V193M88 175V149M88 131V105M88 87V61M88 43V26"${TRACED}>${draw(0, 0.9)}</path>`
  + `<g fill="currentColor" fill-opacity="0.18">${commit(88, 184, 0.15)}${commit(88, 140, 0.35)}${commit(88, 96, 0.55)}${commit(88, 52, 1.5)}</g>`;
// A branch leaves at the second commit, gains two of its own, and merges back.
const GIT_BRANCH = `<path d="M97 184H128C146 184 152 178 152 172M152 154V136M152 118C152 104 146 96 128 96H97"${TRACED}>${draw(0.6, 0.9)}</path>`
  + `<g fill="currentColor" fill-opacity="0.2">${commit(152, 163, 0.85)}${commit(152, 127, 1.15)}</g>`
  // HEAD's tag.
  + `<path opacity="0" d="M106 44H136L144 52L136 60H106A4 4 0 0 1 102 56V48A4 4 0 0 1 106 44Z" fill="currentColor" fill-opacity="0.16">${fadeIn(1.7, 0.3)}</path>`;
const GIT_PULSE = '<circle cx="88" cy="52" r="9" stroke-width="2" stroke-opacity="0"><animate attributeName="r" values="9;24" dur="2.2s" repeatCount="indefinite"/><animate attributeName="stroke-opacity" values="0.8;0" dur="2.2s" repeatCount="indefinite"/></circle>'
  // A change travels up the history to HEAD.
  + '<circle cx="88" cy="214" r="3.5" fill="currentColor" stroke="none" opacity="0"><animate attributeName="cy" values="214;62" dur="3.3s" repeatCount="indefinite"/><animate attributeName="opacity" values="0;1;1;0" keyTimes="0;0.15;0.85;1" dur="3.3s" repeatCount="indefinite"/></circle>';

// ---- Done -----------------------------------------------------------------------------------
const ripple = (b) => `<circle cx="120" cy="112" r="50" stroke-width="2" stroke-opacity="0"><animate attributeName="r" values="50;92"${b ? ` begin="${b}s"` : ''} dur="3s" repeatCount="indefinite"/><animate attributeName="stroke-opacity" values="0.5;0"${b ? ` begin="${b}s"` : ''} dur="3s" repeatCount="indefinite"/></circle>`;
const DONE_RIPPLES = ripple(0) + ripple(1.5);
const DONE_CHECK = `<circle cx="120" cy="112" r="50" stroke-width="3.5" fill="currentColor" fill-opacity="0" transform="rotate(-90 120 112)"${TRACED}>${draw(0, 0.7)}`
  + '<animate attributeName="fill-opacity" values="0;0.14" begin="0.6s" dur="0.4s" fill="freeze"/></circle>'
  + `<path d="M97 113L113 129L145 96" stroke-width="6"${TRACED}>${draw(0.55, 0.45)}</path>`;
// One burst ray: traces out from the circle, then away.
const ray = (d) => `<path d="${d}"${TRACED}><animate attributeName="stroke-dashoffset" values="1;0;-1" keyTimes="0;0.45;1" begin="0.9s" dur="0.7s" fill="freeze"/></path>`;
const DONE_RAYS = ['M177.3 135.7L195.8 143.4', 'M143.7 169.3L151.4 187.8', 'M96.3 169.3L88.6 187.8', 'M62.7 135.7L44.2 143.4',
  'M62.7 88.3L44.2 80.6', 'M96.3 54.7L88.6 36.2', 'M143.7 54.7L151.4 36.2', 'M177.3 88.3L195.8 80.6'].map(ray).join('');
// One piece of confetti rising and fading.
const confetti = (x, r, b, d) => `<circle cx="${x}" cy="210" r="${r}" opacity="0"><animate attributeName="cy" values="214;150" begin="${b}s" dur="${d}s" repeatCount="indefinite"/><animate attributeName="opacity" values="0;1;0" begin="${b}s" dur="${d}s" repeatCount="indefinite"/></circle>`;
const DONE_CONFETTI = '<g fill="currentColor" stroke="none">'
  + confetti(58, 3, 0, 3.4) + confetti(92, 2.5, 1.1, 3.9) + confetti(148, 3.5, 0.5, 3.6)
  + confetti(186, 2.5, 1.7, 4.2) + confetti(72, 2, 2.3, 3.2) + confetti(168, 2, 2.8, 3.8) + '</g>';

// ---- the pictures (Art::layers) --------------------------------------------------------------
// [tone, body, appear]: appear = 0 → an intro layer; > 0 → an ambient layer that fades in then.
const ARTS = {
  welcome: () => [['glow', WELCOME_RIPPLES, 0.9], ['line', WELCOME_DOOR, 0], ['brass', WELCOME_KEY, 0], ['brass', WELCOME_ORBIT, 1.3]],
  install: () => [['line', INSTALL_FRAME, 0], ['line', INSTALL_TYPING, 0.8], ['brass', INSTALL_PROGRESS, 0.8], ['ok', INSTALL_CHECK, 0.8]],
  local: () => [['line', LOCAL_BACK, 0], ['panel', LOCAL_SHEET, 0], ['brass', LOCAL_CARDS, 0], ['panel', LOCAL_FRONT_FILL, 0],
    ['line', LOCAL_FRONT, 0], ['brass', LOCAL_LENS, 1.2]],
  remote: ({ secure = null } = {}) => [['line', REMOTE_DEVICES, 0], ['faint', REMOTE_TRACKS, 0], ['brass', REMOTE_FLOW, 0.9],
    ['glow', REMOTE_ORBITS, 1.1], [secure === false ? 'warn' : secure === true ? 'ok' : 'brass', REMOTE_SHIELD, 0]],
  create: ({ busy = false } = {}) => [['line', CREATE_ENVELOPE, 0], ['glow', busy ? CREATE_RING_FAST : CREATE_RING, busy ? 0 : 1.0],
    ['brass', CREATE_KEY, 0], ['brass', CREATE_SPARKS, 1.2]],
  git: () => [['line', GIT_MAIN, 0], ['brass', GIT_BRANCH, 0], ['glow', GIT_PULSE, 1.4]],
  done: () => [['ok', DONE_RIPPLES, 0.8], ['ok', DONE_CHECK, 0], ['brass', DONE_RAYS, 0], ['brass', DONE_CONFETTI, 1.2]],
};

/** A frame (s) that shows each picture finished, for reduced motion and paused pages. */
export const POSTER = { welcome: 3, install: 4.3, local: 2.6, remote: 2.6, create: 3, git: 2.6, done: 1.22 };
export const NAMES = Object.keys(ARTS);

// An ambient layer fades in once the intro has drawn (Rune: opacity 0 → 1 over 0.5 s, ease-out).
const appear = (s) => `<animate attributeName="opacity" values="0;1" keyTimes="0;1" calcMode="spline" keySplines="0 0 0.58 1" begin="${s}s" dur="0.5s" fill="freeze"/>`;

/** The picture `name` as a standalone, decorative SVG string (aria-hidden). */
export function renderArt(name, opts = {}) {
  const make = ARTS[name];
  if (!make) throw new Error(`art: unknown picture "${name}"`);
  const cls = `art art--${name}${opts.className ? ' ' + opts.className : ''}`;
  const layers = make(opts).map(([tone, body, delay]) => delay > 0
    ? `<g class="t-${tone}" opacity="0">${appear(delay)}${root(body)}</g>`
    : `<g class="t-${tone}">${root(body)}</g>`).join('');
  return `<svg class="${cls}" viewBox="0 0 240 240" aria-hidden="true" focusable="false" data-poster="${POSTER[name]}">${layers}</svg>`;
}

export default { renderArt, NAMES, POSTER, TONE_VARS };
