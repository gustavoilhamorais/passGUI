/* passGUI landing page: the character cast (spec §6). Owner: E2.
 *
 *   mount(container, name, opts) -> Promise<controller>
 *   renderSVG(name, opts)        -> standalone SVG string (resolved colours, inlined gradients)
 *
 * name: 'pip' | 'tico' | 'dado' | 'bubbles' | 'pidge'
 * opts: { size = 120, pose, expression, prop, track = false, blink = true, crop, label = null,
 *         hidden = false (start invisible, for a later play('appear')), facing = 'right',
 *         shader (object with pulse(), called after Pip's 'turn') }
 *
 * Every instance is inline SVG cloned from a string, so parts animate per instance. Poses and
 * expressions are classes on the root (`pose-wave`, `expr-o`); one-shot moves add `play-<move>`
 * for their duration. Idle loops carry `.ambient`; under html.reduced / html.paused they stop and
 * play() resolves at once with the end state. Paints and keyframes live in css/characters.css.
 */

const NS = 'http://www.w3.org/2000/svg';
const DOC = typeof document !== 'undefined' ? document : null;

/* ------------------------------------------------------------------ shared drawing helpers */

const BRASS = '<stop offset="0" stop-color="#FFE3A3"/><stop offset=".45" stop-color="#F0BC58"/><stop offset="1" stop-color="#C98A2B"/>';
const grad = id => `<linearGradient id="${id}" x1="0" y1="0" x2="0" y2="1">${BRASS}</linearGradient>`;
// An eye: the .eye group blinks (scaleY), its parent .look translates. One catchlight, up-right.
const eye = (cls, cx, cy, rx, ry, gx, gy, gr) =>
  `<g class="eye ${cls} ambient"><ellipse class="f-eye" cx="${cx}" cy="${cy}" rx="${rx}" ry="${ry}"/><circle class="glint f-w" cx="${gx}" cy="${gy}" r="${gr}"/></g>`;
// The app's 4-point sparkle, centred on (x, y).
const star = (x, y, r = 10) => `M${x} ${y - r}Q${x} ${y} ${x + r} ${y}Q${x} ${y} ${x} ${y + r}Q${x} ${y} ${x - r} ${y}Q${x} ${y} ${x} ${y - r}Z`;
const zzz = pts => `<g class="zzz">${pts.map(([x, y, s], i) => `<text class="z ambient" x="${x}" y="${y}" font-size="${s}" style="--i:${i}">z</text>`).join('')}</g>`;
const circ = (cx, cy, r) => `M${cx - r} ${cy}a${r} ${r} 0 1 0 ${2 * r} 0a${r} ${r} 0 1 0 ${-2 * r} 0`;

/* ------------------------------------------------------------------ Pip */

// Pip's body: the logo P-key with the key-bow hole enlarged (r38 -> r48) to fit a face.
const limb = d => `<path class="limb" d="${d}"/><path class="limb-in" d="${d}"/>`;
const PIP_BODY = 'M165 104H261A100 100 0 0 1 261 304H211V334H257Q265 334 265 342V356H237V378H265V400Q265 408 257 408H163L151 396V118Q151 104 165 104ZM213 204A48 48 0 1 0 309 204A48 48 0 1 0 213 204Z';
// The exact logo P-key (hole r38), for the header, footer and brand only.
export const LOGO_PKEY = 'M165 104H261A100 100 0 0 1 261 304H211V334H257Q265 334 265 342V356H237V378H265V400Q265 408 257 408H163L151 396V118Q151 104 165 104ZM223 204A38 38 0 1 0 299 204A38 38 0 1 0 223 204Z';

function pipFace(s) {
  const e = s.pose === 'sleep' ? 'sleep' : s.expr;
  const ry = e === 'o' ? 11 : 9;
  const lids = e === 'closed' ? 'M237 207q7-8 14 0M271 207q7-8 14 0' : e === 'sleep' ? 'M237 203q7 7 14 0M271 203q7 7 14 0' : '';
  const eyes = lids ? `<path class="lid" d="${lids}"/>`
    : eye('eye-l', 244, 203, 6.5, ry, 246.5, 208 - ry, 2.6) + eye('eye-r', 278, 203, 6.5, ry, 280.5, 208 - ry, 2.6);
  const mouth =
    e === 'o' ? `<path class="mouth f-dk" d="${circ(261, 229, 5)}"/>`
    : e === 'sleep' ? `<path class="mouth f-dk" d="${circ(261, 227, 3.6)}"/>`
    : e === 'worried' ? '<path class="mouth" d="M253 227Q261 221 269 227"/>'
    : e === 'grin' ? '<path class="mouth f-dk" d="M250 220Q261 237 272 220Z"/><ellipse class="tongue f-blush" cx="261" cy="225.4" rx="5.4" ry="2.8"/>'
    : '<path class="mouth" d="M253 222Q261 230 269 222"/>';
  const brows = e === 'worried' ? '<path class="brow" d="M235 188L249 183M273 183L287 188"/>' : '';
  return `<ellipse class="blush blush-l f-blush" cx="228" cy="220" rx="7" ry="4"/><ellipse class="blush blush-r f-blush" cx="294" cy="220" rx="7" ry="4"/><g class="look">${eyes}</g>${brows}${mouth}`;
}

const PIP = {
  look: [7, 5.1],
  fc: [123, 90.8],
  poses: ['idle', 'sit', 'wave', 'point', 'walk', 'carry', 'read', 'polish', 'sleep'],
  exprs: ['happy', 'o', 'worried', 'grin', 'closed'],
  moves: { turn: 1100, hop: 860, squash: 620, appear: 720 },
  autoProp: { read: 'book', polish: 'cloth' },
  // [slot, markup] in logo units; 'h' = the right mitten (follows the arm), 'b' = in front of the body.
  props: {
    book: ['b', '<g class="book"><path class="f-lo" d="M205 306L251 315L297 306V347L251 356L205 347Z"/><path class="f-face" d="M209 301Q230 294 251 305Q272 294 293 301V341Q272 334 251 345Q230 334 209 341Z"/><path class="book-ln" d="M220 311q12-4 23 1M220 321q12-4 23 1M259 312q12-5 23-1M259 322q12-5 23-1"/><path d="M251 305V345"/></g>'],
    cloth: ['h', '<path class="cloth f-cream" d="M366 357q10-7 20-1t21-1q5 12 0 25q-10 6-20 0t-20 1q-5-12-1-24Z"/><path class="cloth-ln" d="M374 369q7-4 13 0t13 0"/>'],
    stub: ['h', '<g class="stub"><path class="f-card" d="M446 340V386H378l5-5.75-5-5.75 5-5.75-5-5.75 5-5.75-5-5.75 5-5.75-5-5.75Z"/><path class="stub-ln" d="M398 355H432M398 370H420"/></g>'],
    hook: ['h', `<g class="hook"><path class="hk-o" d="${circ(377, 371, 15)}M377 386v13q0 12-11 12t-11-10"/><path class="hk-b" d="${circ(377, 371, 15)}M377 386v13q0 12-11 12t-11-10"/></g>`],
  },
  svg: (u, s, P) => `<defs>${grad('pg' + u)}</defs>`
    + '<ellipse class="shadow ambient" cx="122" cy="226" rx="46" ry="5"/>'
    + '<g class="flip"><g class="act"><g class="rig ambient">'
    + '<g class="pip-body" transform="translate(120 122) scale(.6) translate(-256 -256)">'
    + '<ellipse class="foot foot-l f-lo ambient" cx="184" cy="414" rx="22" ry="11"/>'
    + '<ellipse class="foot foot-r f-lo ambient" cx="238" cy="414" rx="22" ry="11"/>'
    + `<g class="arm arm-l ambient">${limb('M156 252C126 262 108 284 102 314')}<circle class="mitten f-mid" cx="100" cy="321" r="11"/></g>`
    + `<g class="arm arm-r ambient">${limb('M326 276C356 290 372 314 376 344')}<g class="prop">${P.h}</g><circle class="mitten f-mid" cx="377" cy="351" r="11"/></g>`
    + `<path class="body" fill="url(#pg${u})" fill-rule="evenodd" d="${PIP_BODY}"/>`
    + '<path class="sheen" d="M167 130V244M291 121A88 88 0 0 1 333 154"/>'
    + `<g class="prop-b">${P.b}</g>`
    + '<circle class="face-bg f-face" cx="261" cy="204" r="48"/>'
    + `<g class="face">${pipFace(s)}</g>`
    + '</g></g></g></g>'
    + zzz([[170, 44, 18], [188, 29, 23], [208, 13, 28]])
    + `<path class="spark f-mid ambient" d="${star(214, 104, 9)}"/>`,
  face: pipFace,
};

/* ------------------------------------------------------------------ Tico */

const TICO_X = [89, 100, 111, 129, 140, 151];
function ticoFace(s) {
  const m = s.hurry || s.expr === 'worried' ? '<path class="mouth" d="M112 137Q116 133 120 137Q124 141 128 137"/>'
    : s.expr === 'o' ? `<path class="mouth f-dk" d="${circ(120, 138, 4)}"/>`
    : s.expr === 'grin' ? '<path class="mouth f-dk" d="M111 133Q120 146 129 133Z"/>'
    : '<path class="mouth" d="M112 134Q120 141 128 134"/>';
  return '<ellipse class="blush f-blush" cx="96" cy="130" rx="6" ry="3.5"/><ellipse class="blush f-blush" cx="144" cy="130" rx="6" ry="3.5"/>'
    + `<g class="look">${eye('eye-l', 104, 116, 6, 8, 106, 112, 2.2)}${eye('eye-r', 136, 116, 6, 8, 138, 112, 2.2)}</g>${m}`;
}
const TICO = {
  look: [5, 3.5],
  fc: [120, 124],
  poses: ['idle'],
  exprs: ['happy', 'o', 'worried', 'grin'],
  moves: { hop: 860, squash: 620 },
  props: {},
  svg: (u, s) => `<defs>${grad('tg' + u)}</defs>`
    + '<ellipse class="shadow ambient" cx="120" cy="226" rx="52" ry="5"/>'
    + '<g class="act"><g class="rig ambient">'
    + '<ellipse class="foot foot-l f-o" cx="98" cy="212" rx="15" ry="8"/><ellipse class="foot foot-r f-o" cx="142" cy="212" rx="15" ry="8"/>'
    + '<circle class="bow" cx="120" cy="22" r="9"/><circle class="bow-in" cx="120" cy="22" r="5"/>'
    + '<rect class="crown f-mid" x="110" y="32" width="20" height="16" rx="4"/>'
    + '<rect class="btn-l f-mid" x="54" y="62" width="18" height="12" rx="4" transform="rotate(-40 63 68)"/>'
    + '<rect class="btn-r f-mid" x="168" y="62" width="18" height="12" rx="4" transform="rotate(40 177 68)"/>'
    + `<circle class="case" fill="url(#tg${u})" cx="120" cy="130" r="80"/>`
    + '<circle class="track" cx="120" cy="130" r="68"/>'
    + `<circle class="ring" cx="120" cy="130" r="68" pathLength="1" transform="rotate(-90 120 130)" style="stroke-dashoffset:${s.elapsed || 0}"/>`
    + '<circle class="face-bg f-card" cx="120" cy="130" r="60"/><path class="ticks" d="M120 75v6M175 130h-6M65 130h6"/>'
    + `<g class="face">${ticoFace(s)}</g>`
    + `<g class="digits">${TICO_X.map((x, i) => `<text class="dg" x="${x}" y="170">${s.digits[i]}</text>`).join('')}</g>`
    + '<path class="sweat ambient" d="M176 90q7 9 0 15q-7-6 0-15z"/>'
    + '</g></g>',
  face: ticoFace,
};

/* ------------------------------------------------------------------ Dado */

function dadoFace(s) {
  const g = s.excellent || s.expr === 'grin';
  const m = g ? '<path class="mouth f-dk" d="M76 142Q84 160 97 151Z"/>'
    : s.expr === 'o' ? `<path class="mouth f-dk" d="${circ(86, 149, 4)}"/>`
    : '<path class="mouth" d="M78 145Q86 153 93 151"/>';
  return '<ellipse class="blush f-blush" cx="63" cy="134" rx="5" ry="3" transform="rotate(27 63 134)"/><ellipse class="blush f-blush" cx="107" cy="156" rx="5" ry="3" transform="rotate(27 107 156)"/>'
    + `<g class="look"><g transform="rotate(27 72.4 122.8)">${eye('eye-l', 72.4, 122.8, 6, 8.6, 74.3, 119, 2.1)}</g><g transform="rotate(27 97.6 135.8)">${eye('eye-r', 97.6, 135.8, 6, 8.6, 99.5, 132, 2.1)}</g></g>${m}`;
}
const DADO = {
  look: [3, 2.5],
  fc: [86, 132],
  poses: ['idle'],
  exprs: ['happy', 'grin', 'o'],
  moves: { roll: 900, hop: 860, squash: 620 },
  props: {},
  svg: (u, s) => '<ellipse class="shadow ambient" cx="120" cy="222" rx="60" ry="6"/>'
    + '<g class="act"><g class="rig ambient">'
    + '<g class="feet"><ellipse class="foot f-o" cx="86" cy="190" rx="14" ry="7"/><ellipse class="foot f-o" cx="156" cy="190" rx="14" ry="7"/></g>'
    + '<g class="cube"><path class="face-top f-hi" d="M120 40L190 76L120 112L50 76Z"/>'
    + '<path class="face-left f-mid" d="M50 76L120 112V196L50 160Z"/>'
    + '<path class="face-right f-lo" d="M190 76V160L120 196V112Z"/>'
    + '<g class="keyhole f-o ns" transform="translate(120 76) scale(1 .52) translate(-120 -76)"><circle cx="120" cy="72" r="7.5"/><path d="M116 76L113 90H127L124 76Z"/></g>'
    + `<g class="pips f-o ns">${[[137.5, 124], [155, 136], [172.5, 148]].map(([x, y]) => `<ellipse cx="${x}" cy="${y}" rx="6" ry="7.5" transform="rotate(-27 ${x} ${y})"/>`).join('')}</g></g>`
    + `<g class="face">${dadoFace(s)}</g>`
    + `<g class="sparkles">${[[40, 44, 10], [204, 52, 8], [210, 150, 9]].map(([x, y, r], i) => `<path class="sp f-mid ambient" style="--i:${i}" d="${star(x, y, r)}"/>`).join('')}</g>`
    + '</g></g>',
  face: dadoFace,
};

/* ------------------------------------------------------------------ Bubbles / Bolha */

const WAVE_A = 'M40 88Q64 82 88 88T136 88T184 88T232 88';
const WAVE_B = 'M40 88Q64 94 88 88T136 88T184 88T232 88';
function fishFace(s) {
  const o = s.expr === 'o' || s.puzzled;
  return `<ellipse class="blush f-blush" cx="103" cy="149" rx="5" ry="3"/><g class="look">${eye('eye-l', 98, 134, 5, 7, 99.6, 131, 2)}</g>`
    + (o ? `<path class="mouth" d="${circ(84, 146, 3)}"/>` : '<path class="mouth" d="M84 145q4 5 10 1"/>');
}
const BUBBLES = {
  look: [2.5, 2.5],
  fc: [98, 134],
  poses: ['idle'],
  exprs: ['happy', 'o'],
  moves: { hop: 860, squash: 620 },
  props: {},
  svg: (u, s) => `<defs><linearGradient id="fg${u}" x1="0" y1="0" x2="0" y2="1"><stop class="s-fh" offset="0"/><stop class="s-fl" offset="1"/></linearGradient>`
    + `<clipPath id="bw${u}"><circle cx="120" cy="136" r="81"/></clipPath></defs>`
    + '<ellipse class="shadow ambient" cx="120" cy="226" rx="70" ry="6"/>'
    + '<g class="act"><g class="rig">'
    + `<g clip-path="url(#bw${u})"><circle class="glass" cx="120" cy="136" r="82"/><rect class="water-u" x="30" y="88" width="180" height="140"/><rect class="water f-water" x="30" y="88" width="180" height="140"/>`
    + `<path class="wave ambient" d="${WAVE_A}"><animate attributeName="d" dur="3s" repeatCount="indefinite" values="${WAVE_A};${WAVE_B};${WAVE_A}" calcMode="spline" keySplines=".45 0 .55 1;.45 0 .55 1"/></path>`
    + '<g class="pebbles"><ellipse class="f-peb" cx="92" cy="207" rx="12" ry="6"/><ellipse class="f-peb" cx="146" cy="206" rx="12" ry="6"/><ellipse class="f-peb" cx="119" cy="211" rx="10" ry="5"/></g>'
    + '<g class="fish ambient"><g class="fish-flip ambient">'
    + `<g class="tail ambient"><path class="f-fish" d="M144 136h6v8h-6z"/><path fill="url(#fg${u})" fill-rule="evenodd" d="${circ(161, 140, 14)}Z${circ(161, 140, 5.5)}Z"/></g>`
    + '<path class="fin f-fish" d="M106 118Q117 100 133 116"/>'
    + `<ellipse class="body" fill="url(#fg${u})" cx="116" cy="140" rx="34" ry="24"/>`
    + '<path class="scales" d="M118 133q4 7 0 14M128 133q4 7 0 14M138 134q3 6 0 12"/>'
    + `<g class="face">${fishFace(s)}</g>`
    + '<g class="air">' + [[80, 132, 3.5], [74, 128, 2.5], [84, 130, 4.5]].map(([x, y, r], i) => `<circle class="ab ambient" style="--i:${i}" cx="${x}" cy="${y}" r="${r}"/>`).join('') + '</g>'
    + '</g></g></g>'
    + '<circle class="bowl" cx="120" cy="136" r="82"/><path class="hl" d="M62 112A64 64 0 0 1 86 76"/>'
    + '<ellipse class="rim" cx="120" cy="62" rx="44" ry="8"/>'
    + `<g class="bubble"><g class="bb"><circle class="ttrack" cx="156" cy="34" r="31"/><circle class="timer" cx="156" cy="34" r="31" pathLength="1" transform="rotate(-90 156 34)"/>`
    + '<circle class="bub" cx="156" cy="34" r="25"/><path class="bub-hl" d="M141 26q4-8 12-10"/>'
    + `<text class="secret" x="156" y="38">${esc(s.secret || '••••••')}</text></g>`
    + '<g class="drops">' + [0, 60, 120, 180, 240, 300].map(a => `<circle class="drop" cx="156" cy="34" r="3" style="--a:${a}deg"/>`).join('') + '</g></g>'
    + '<text class="question" x="186" y="46">?</text>'
    + '</g></g>',
  face: fishFace,
};

/* ------------------------------------------------------------------ Pidge / Pombo */

function pidgeFace(s) {
  const sl = s.sleep || s.pose === 'sleep';
  return '<ellipse class="blush f-blush" cx="163" cy="101" rx="5" ry="3"/>'
    + (sl ? '<path class="lid" d="M151 86Q158 92 165 86"/>'
      : `<circle class="eye-ring" cx="158" cy="85" r="9"/><g class="look">${eye('eye-l', 158, 85, 5.5, 7, 159.8, 81.6, 2.2)}</g>`);
}
const PIDGE = {
  look: [2.5, 2],
  fc: [157, 86],
  poses: ['idle', 'sleep'],
  exprs: ['happy'],
  moves: { sip: 1400, wake: 650, hop: 860, squash: 620 },
  props: {
    tea: ['h', '<g class="tea"><ellipse class="f-card" cx="160" cy="166" rx="19" ry="4.5"/><path class="f-card" d="M146 146h28v6q0 13-14 13t-14-13Z"/><path class="band" d="M147 152h26"/><path d="M174 149q8 0 8 6t-8 6"/>'
      + '<g class="steam"><path d="M155 140q-4-5 0-9t0-9"><animate attributeName="opacity" dur="2.4s" repeatCount="indefinite" values="0;.9;0"/></path><path d="M165 141q-4-5 0-9t0-9"><animate attributeName="opacity" dur="2.4s" begin="-1.2s" repeatCount="indefinite" values="0;.9;0"/></path></g></g>'],
    letter: ['b', '<g class="letter"><rect class="f-card" x="160" y="196" width="34" height="22" rx="3"/><path d="M161 198l16 11 16-11"/><path class="heart" d="M177 211c-3-3-5-4-5-6a2.4 2.4 0 0 1 5-1a2.4 2.4 0 0 1 5 1c0 2-2 3-5 6z"/></g>'],
  },
  svg: (u, s, P) => '<ellipse class="shadow ambient" cx="120" cy="224" rx="56" ry="5"/>'
    + '<g class="act"><g class="rig ambient">'
    + `<g class="prop-b">${P.b}</g>`
    + '<path class="tail f-steel2" d="M78 150L36 132Q28 152 40 172Z"/>'
    + '<path class="body f-steel" d="M64 160C64 116 98 96 134 104C166 112 176 140 170 168C164 196 136 210 112 208C84 206 64 190 64 160Z"/>'
    + '<path class="belly f-cream ns" d="M122 150C152 147 168 162 163 180C157 198 133 206 113 202C129 192 135 170 122 150Z"/>'
    + '<path class="neck" d="M128 105C140 110 149 116 155 124"/>'
    + '<g class="pendant"><path class="string" d="M141 119Q145 128 147 134"/><circle class="kbow" cx="147" cy="139" r="5"/><path class="kshaft" d="M147 144v11M147 151h4"/></g>'
    + '<g class="head-g ambient"><circle class="head f-steel" cx="150" cy="89" r="30"/>'
    + '<path class="beak f-mid" d="M176 89Q191 94 178 100Z"/><ellipse class="cere f-cream" cx="176" cy="88" rx="4" ry="2.5"/>'
    + `<g class="face">${pidgeFace(s)}</g></g>`
    + '<ellipse class="foot f-mid" cx="102" cy="208" rx="13" ry="6.5"/><ellipse class="foot f-mid" cx="131" cy="210" rx="13" ry="6.5"/>'
    + `<g class="wing ambient"><path class="f-steel2" d="M84 140C104 128 132 136 138 160C122 172 96 172 80 160Z"/><path class="bars" d="M95 149q12-5 23 1M91 157q14-4 27 2"/><g class="prop">${P.h}</g></g>`
    + '</g></g>'
    + zzz([[180, 60, 16], [195, 45, 20], [212, 28, 25]]),
  face: pidgeFace,
};

const DEFS = { pip: PIP, tico: TICO, dado: DADO, bubbles: BUBBLES, pidge: PIDGE };
export const NAMES = Object.keys(DEFS);

function esc(t) { return String(t).replace(/[&<>"]/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]); }

function propMarkup(def, names) {
  const P = { h: '', b: '' };
  for (const n of names) { const p = def.props[n]; if (p) P[p[0]] += p[1]; }
  return P;
}
function propNames(v) { return v ? String(Array.isArray(v) ? v.join(' ') : v).split(/[\s,+]+/).filter(Boolean) : []; }

function initialState(name, def, o) {
  const pose = def.poses.includes(o.pose) ? o.pose : o.sleep && def.poses.includes('sleep') ? 'sleep' : 'idle';
  const explicit = o.prop !== undefined;
  const props = explicit ? propNames(o.prop) : propNames(def.autoProp?.[pose]);
  return {
    pose, expr: def.exprs.includes(o.expression) ? o.expression : 'happy', props, propAuto: !explicit,
    digits: String(o.digits || '312091').replace(/\D/g, '').padStart(6, '0').slice(-6),
    elapsed: o.progress || 0, hurry: !!o.hurry, excellent: !!o.excellent, sleep: pose === 'sleep' || !!o.sleep,
    secret: o.secret, puzzled: false,
  };
}
function rootClasses(name, s, o) {
  return `char char--${name} pose-${s.pose} expr-${s.expr}`
    + (s.hurry ? ' is-hurry' : '') + (s.excellent ? ' is-excellent' : '')
    + (o.facing === 'left' ? ' is-left' : '') + (o.blink === false ? ' no-blink' : '') + (o.hidden ? ' is-hidden' : '')
    + ((o.size ?? 120) <= 72 ? ' char--sm' : '') + (o.crop ? ' char--crop' : '');
}
function viewBox(name, o) { return name === 'pip' && o.crop === 'face' ? '86 52 76 76' : '0 0 240 240'; }

/* ------------------------------------------------------------------ renderSVG (standalone) */

// Resolved sRGB values of the §2.2 character tokens, for a standalone SVG (OG image).
const HEX = {
  o: '#0c0f16', face: '#fdf4e3', eye: '#0d121b', blush: '#f49f818c', steel: '#a1a5ac', steel2: '#7c8089',
  cream: '#f5eee0', fh: '#fcb452', fl: '#ea7d2e', water: '#add9e873', wline: '#74a8b8', iris: '#62b995',
  card: '#ffffff', onpaper: '#151923', ok: '#008450', warn: '#c85d00', accent: '#9c5906', muted: '#6a6f78', peb: '#989fab', sweat: '#a9d9f1',
};
const STATIC_CSS = `§.char--crop{overflow:hidden}§{fill:none;stroke:${HEX.o};stroke-width:3px;stroke-linecap:round;stroke-linejoin:round;overflow:visible}
§ text{stroke:none}§ .f-hi{fill:#FFE3A3}§ .f-mid{fill:#F0BC58}§ .f-lo{fill:#C98A2B}§ .f-face{fill:${HEX.face}}§ .f-card{fill:${HEX.card}}
§ .f-cream{fill:${HEX.cream}}§ .f-o{fill:${HEX.o}}§ .f-dk{fill:${HEX.eye}}§ .f-eye{fill:${HEX.eye};stroke:none}§ .f-w{fill:#fff;stroke:none}
§ .f-blush{fill:${HEX.blush};stroke:none}§ .f-steel{fill:${HEX.steel}}§ .f-steel2{fill:${HEX.steel2}}§ .f-water{fill:${HEX.water};stroke:none}
§ .f-peb{fill:${HEX.peb};stroke-width:2px}§ .f-fish{fill:${HEX.fh}}§ .s-fh{stop-color:${HEX.fh}}§ .s-fl{stop-color:${HEX.fl}}§ .ns{stroke:none}
§ .shadow{fill:#0204071f;stroke:none}§ .zzz,§ .spark,§ .sweat,§ .bubble,§ .question,§ .sparkles{display:none}
§.pose-sleep .zzz,§.pose-polish .spark,§.is-hurry .sweat,§.is-excellent .sparkles{display:inline}
§ .z{font-family:Inter,system-ui,sans-serif;font-weight:700;fill:${HEX.muted}}§ .drop{display:none}§ .pip-body{stroke-width:5px}
§ .pip-body .mouth,§ .lid,§ .brow{stroke-width:4.5px}§ .tongue{fill:#e98a76}§ .arm,§ .prop{transform-box:fill-box}
§ .arm-l{transform-origin:100% 0}§ .arm-r{transform-origin:0 0}§ .prop{transform-origin:50% 50%}
§.pose-wave .arm-r{transform:rotate(-80deg)}§.pose-point .arm-r{transform:rotate(-70deg)}§.pose-carry .arm-l{transform:rotate(105deg)}
§.pose-carry .arm-r{transform:rotate(-100deg)}§.pose-carry .prop{transform:rotate(100deg)}§.pose-read .arm-r{transform:rotate(58deg)}
§.pose-read .arm-l{transform:rotate(-20deg)}§ .limb{stroke-width:11.5px}§ .limb-in{stroke:#F0BC58;stroke-width:5.2px}§ .sheen{stroke:#fff;stroke-opacity:.42;stroke-width:7px}
§ .book-ln{stroke-opacity:.35;stroke-width:3.5px}§ .ticks{stroke-width:2.5px;opacity:.4}§ .glass{fill:#ffffff1f;stroke:none}§ .water-u{fill:#fff;opacity:.55;stroke:none}
§.char--dado .blush,§.char--bubbles .blush{fill:#e8705a8c}§.pose-read .look{transform:translate(3px,4px)}§.pose-polish .arm-r{transform:rotate(-60deg)}
§.pose-sit .rig{transform:translateY(10px)}§ .hk-o{stroke-width:10px}§ .hk-b{stroke:#C98A2B;stroke-width:5px}
§ .stub-ln,§ .cloth-ln{stroke:${HEX.o};stroke-opacity:.4;stroke-width:4px}§ .book path{stroke-width:4px}
§ .bow-in{stroke:#C98A2B}§ .track{stroke:#7a4d0f40;stroke-width:8px}§ .ring{stroke:${HEX.ok};stroke-width:8px;stroke-dasharray:1}
§.is-hurry .ring{stroke:${HEX.warn}}§ .dg{font:600 18px ui-monospace,Menlo,Consolas,monospace;fill:${HEX.onpaper};text-anchor:middle}
§ .sweat{fill:${HEX.sweat};stroke-width:2px}§ .scales{stroke-width:2px;opacity:.35}§ .bowl{stroke-width:3px}
§ .hl{stroke:#fff;stroke-opacity:.7;stroke-width:4px}§ .rim{fill:${HEX.card};fill-opacity:.55}§ .wave{stroke:${HEX.wline};stroke-width:2.5px}
§ .ab{fill:#ffffffa0;stroke:${HEX.wline};stroke-width:1.5px}§ .mouth{stroke-width:2.6px}§ .bub{fill:#ffffff8c;stroke:${HEX.wline};stroke-width:2.5px}
§ .neck{stroke:${HEX.iris};stroke-width:8px}§ .eye-ring{stroke:${HEX.cream};stroke-width:2px;fill:none}§ .string{stroke-width:1.5px}
§ .kbow,§ .kshaft{stroke:#C98A2B;stroke-width:2.5px}§ .bars{stroke-width:2px;opacity:.5}§ .band{stroke:#F0BC58;stroke-width:4px}
§ .steam{stroke:${HEX.muted};stroke-width:2px}§ .heart{fill:#e98a76;stroke:none}§ .cere{stroke-width:1.5px}§ .sp{stroke-width:2px}`;

/** A standalone SVG string: colours resolved to sRGB, gradients inlined, the pose drawn still.
 *  opts: { size = 240, pose, expression, prop, crop, id, title } plus per-character state:
 *  tico { digits, progress, hurry }, dado { excellent }, bubbles { secret, holding }, pidge { sleep }. */
export function renderSVG(name, opts = {}) {
  const def = DEFS[name];
  if (!def) throw new Error(`characters: unknown character "${name}"`);
  const id = opts.id || `c${name[0]}${Math.random().toString(36).slice(2, 6)}`;
  const s = initialState(name, def, opts);
  const size = opts.size ?? 240;
  const cls = rootClasses(name, s, { ...opts, size: 240 }) + (opts.holding ? ' is-holding' : '');
  const body = def.svg(id, s, propMarkup(def, s.props)).replace(/<animate[^>]*\/>/g, '');
  // Keep only the rules whose classes all occur in this drawing (one character's share of STATIC_CSS).
  const used = new Set((cls + ' ' + [...body.matchAll(/class="([^"]+)"/g)].map(m => m[1]).join(' ')).split(/\s+/));
  const keep = sel => (sel.match(/\.[\w-]+/g) || []).every(k => used.has(k.slice(1)));
  const css = STATIC_CSS.replace(/\n/g, '').replace(/([^{}]+)\{([^}]*)\}/g, (_, sel, d) => {
    const ok = sel.split(',').filter(keep);
    return ok.length ? `${ok.join(',')}{${d}}` : '';
  }).replaceAll('§', '#' + id) + (opts.holding ? `#${id} .bubble{display:inline}#${id} .timer{stroke:${HEX.accent};stroke-width:3px;stroke-dasharray:1;stroke-dashoffset:${opts.progress || 0}}#${id} .ttrack{stroke:${HEX.wline};stroke-opacity:.3;stroke-width:3px}#${id} .secret{font:600 12px ui-monospace,monospace;fill:${HEX.onpaper};text-anchor:middle}` : '');
  const title = opts.title ? `<title>${esc(opts.title)}</title>` : '';
  return `<svg xmlns="${NS}" id="${id}" class="${cls}" viewBox="${viewBox(name, opts)}" width="${size}" height="${size}"${title ? ' role="img"' : ' aria-hidden="true"'}>${title}<style>${css}</style>${body}</svg>`;
}

/* ------------------------------------------------------------------ runtime: motion state, tracking */

const root = DOC && DOC.documentElement;
const still = () => !!root && (root.classList.contains('reduced') || root.classList.contains('paused'));
const reduced = () => !!root && root.classList.contains('reduced');
const live = new Set();          // every mounted controller
let booted = false, io = null, raf = 0, lastT = 0;
let coarse = null;

function boot() {
  if (booted || !DOC) return;
  booted = true;
  coarse = matchMedia('(pointer: coarse)');
  io = new IntersectionObserver(entries => {
    for (const e of entries) {
      const c = e.target.__char;
      if (!c) continue;
      c._vis = e.isIntersecting;
      c.el.classList.toggle('is-off', !e.isIntersecting);
      c._smil();
    }
  }, { rootMargin: '80px' });
  addEventListener('pointermove', e => {
    if (still() || coarse.matches || e.pointerType === 'touch') return;
    let any = false;
    for (const c of live) if (c._track && c._vis) { c._aim(e.clientX, e.clientY); any = true; }
    if (any) kick();
  }, { passive: true });
  // Follow html.reduced / html.paused (written by motion.js): SMIL, eyes.
  new MutationObserver(() => {
    for (const c of live) { c._smil(); if (still() && c._track) { c._tx = c._ty = 0; c._lx = c._ly = 0; c._applyLook(); } }
  }).observe(root, { attributes: true, attributeFilter: ['class'] });
}

function kick() { if (!raf) raf = requestAnimationFrame(tick); }
function tick(t) {
  const dt = lastT ? Math.min(64, t - lastT) : 16;
  lastT = t;
  const f = 1 - Math.exp(-dt / 85);
  let busy = false;
  for (const c of live) {
    if (!c._moving) continue;
    c._lx += (c._tx - c._lx) * f;
    c._ly += (c._ty - c._ly) * f;
    if (Math.abs(c._tx - c._lx) < 0.02 && Math.abs(c._ty - c._ly) < 0.02) { c._lx = c._tx; c._ly = c._ty; c._moving = false; } else busy = true;
    c._applyLook();
  }
  if (busy) raf = requestAnimationFrame(tick); else { raf = 0; lastT = 0; }
}

const later = (c, fn, ms) => { const id = setTimeout(() => { c._timers.delete(id); fn(); }, ms); c._timers.add(id); return id; };

/* ------------------------------------------------------------------ mount */

/** Mount a character into `container`. Resolves to its controller. */
export async function mount(container, name, opts = {}) {
  const def = DEFS[name];
  if (!def) throw new Error(`characters: unknown character "${name}"`);
  if (!container) throw new Error('characters: mount() needs a container element');
  boot();
  const s = initialState(name, def, opts);
  const u = `${name[0]}${Math.random().toString(36).slice(2, 7)}${live.size}`;
  const size = opts.size ?? 120;
  const label = opts.label;
  const vb = viewBox(name, opts);
  const html = `<svg class="${rootClasses(name, s, opts)}" viewBox="${vb}" width="${size}" height="${size}" focusable="false"`
    + (label ? ` role="img" aria-label="${esc(label)}"` : ' aria-hidden="true"')
    + ` style="--blink-delay:${(Math.random() * 4).toFixed(2)}s;--bd:${(-Math.random() * 3.2).toFixed(2)}s">`
    + def.svg(u, s, propMarkup(def, s.props)) + '</svg>';
  container.insertAdjacentHTML('beforeend', html);
  const el = container.lastElementChild;
  const q = sel => el.querySelector(sel);
  const vbN = vb.split(' ').map(Number);

  const c = {
    el, name,
    _vis: true, _track: !!opts.track, _tx: 0, _ty: 0, _lx: 0, _ly: 0, _ox: 0, _oy: 0, _moving: false,
    _timers: new Set(), _play: null, _hold: null,

    /* --- shared API --- */
    pose(p) {
      if (!def.poses.includes(p)) p = 'idle';
      const was = s.pose;
      if (p === was) return c;
      el.classList.replace(`pose-${was}`, `pose-${p}`);
      s.pose = p;
      if (name === 'pidge') { s.sleep = p === 'sleep'; }
      if (s.propAuto) setProps(propNames(def.autoProp?.[p]), true);
      if (was === 'sleep' || p === 'sleep') renderFace();
      return c;
    },
    expression(x) {
      if (!def.exprs.includes(x)) x = 'happy';
      el.classList.replace(`expr-${s.expr}`, `expr-${x}`);
      s.expr = x;
      renderFace();
      return c;
    },
    prop(v) { setProps(propNames(v), false); return c; },
    play(m) {
      if (name === 'dado' && m === 'roll') return c.roll();
      if (name === 'bubbles' && m === 'pop') return c.pop();
      if (name === 'pidge' && m === 'sip') return c.sip();
      if (name === 'pidge' && m === 'wake') return c.wake();
      return run(m);
    },
    lookAt(x, y) {
      if (x == null || y == null) { c._tx = c._ty = 0; c._moving = true; }
      else c._aim(x, y);
      if (reduced()) { c._lx = c._tx; c._ly = c._ty; c._applyLook(); }
      else kick();
      return c;
    },
    faceCenter() {
      const f = q('.face-bg') || q('.head') || q('.face');
      const r = f.getBoundingClientRect();
      return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
    },
    face(dir) { el.classList.toggle('is-left', dir === 'left'); return c; },
    label(text) {
      if (text) { el.setAttribute('role', 'img'); el.setAttribute('aria-label', text); el.removeAttribute('aria-hidden'); }
      else { el.removeAttribute('role'); el.removeAttribute('aria-label'); el.setAttribute('aria-hidden', 'true'); }
      return c;
    },
    track(on) { c._track = !!on; if (!on) c.lookAt(null); return c; },
    destroy() {
      for (const t of c._timers) clearTimeout(t);
      c._timers.clear();
      if (c._hold) cancelAnimationFrame(c._hold.raf), clearInterval(c._hold.iv);
      live.delete(c); io && io.unobserve(el); el.remove();
    },

    /* --- internals --- */
    _aim(x, y) {
      const r = el.getBoundingClientRect();
      if (!r.width) return;
      const k = r.width / vbN[2];
      const fx = r.left + (def.fc[0] - vbN[0]) * k, fy = r.top + (def.fc[1] - vbN[1]) * k;
      const dx = x - fx, dy = y - fy, d = Math.hypot(dx, dy) || 1;
      const reach = Math.min(1, d / (r.width * 0.9 + 40));
      const flip = el.classList.contains('is-left') ? -1 : 1;
      c._tx = (dx / d) * reach * def.look[0] * flip;
      c._ty = (dy / d) * reach * def.look[1];
      c._moving = true;
    },
    _applyLook() {
      const lk = q('.look');
      if (lk) lk.style.transform = (c._lx || c._ly || c._ox || c._oy) ? `translate(${(c._lx + c._ox).toFixed(2)}px,${(c._ly + c._oy).toFixed(2)}px)` : '';
    },
    _smil() {
      if (!el.pauseAnimations) return;
      if (still()) { el.pauseAnimations(); if (reduced()) el.setCurrentTime(0); }
      else if (c._vis) el.unpauseAnimations();
      else el.pauseAnimations();
    },
  };

  function renderFace() {
    const f = q('.face');
    if (f) { f.innerHTML = def.face(s); c._applyLook(); }
  }
  function setProps(names, auto) {
    s.props = names;
    s.propAuto = auto;
    const P = propMarkup(def, names);
    const h = q('.prop'), b = q('.prop-b');
    if (h) h.innerHTML = P.h;
    if (b) b.innerHTML = P.b;
    c._smil();
  }
  // One-shot move: add play-<m> for its duration. Resolves at the end (or at once when still).
  function run(m, ms = def.moves[m]) {
    if (m === 'appear') el.classList.remove('is-hidden');
    if (!ms) return Promise.resolve();
    if (c._play) c._play.finish();
    if (still()) { if (m === 'turn') opts.shader?.pulse?.(); return Promise.resolve(); }
    const cls = `play-${m}`;
    el.classList.remove(cls);
    void el.getBoundingClientRect(); // restart the keyframes if the same move is replayed
    el.classList.add(cls);
    return new Promise(res => {
      const h = {
        finish() {
          if (c._play !== h) return;
          c._play = null; clearTimeout(t); c._timers.delete(t);
          el.classList.remove(cls);
          if (m === 'turn') opts.shader?.pulse?.();
          res();
        },
      };
      const t = later(c, () => h.finish(), ms + 40);
      c._play = h;
    });
  }

  /* --- per-character extras --- */
  if (name === 'tico') {
    const ring = q('.ring');
    const dg = [...el.querySelectorAll('.dg')];
    c.setProgress = v => { s.elapsed = Math.min(1, Math.max(0, +v || 0)); ring.style.strokeDashoffset = s.elapsed.toFixed(4); return c; };
    c.setDigits = str => {
      const d = String(str).replace(/\D/g, '').padStart(6, '0').slice(-6);
      s.digits = d;
      dg.forEach((t, i) => {
        if (t.textContent === d[i]) return;
        if (still()) { t.textContent = d[i]; return; }
        later(c, () => {
          t.classList.remove('flip'); void t.getBBox(); t.classList.add('flip');
          later(c, () => { t.textContent = d[i]; }, 150);
          later(c, () => t.classList.remove('flip'), 320);
        }, i * 40);
      });
      return c;
    };
    c.hurry = on => { on = !!on; if (on !== s.hurry) { s.hurry = on; el.classList.toggle('is-hurry', on); renderFace(); } return c; };
  }

  if (name === 'dado') {
    c.roll = () => run('roll');
    c.excellent = on => { on = !!on; if (on !== s.excellent) { s.excellent = on; el.classList.toggle('is-excellent', on); renderFace(); } return c; };
  }

  if (name === 'bubbles') {
    const timer = q('.timer'), secret = q('.secret');
    let done = null;
    const stopClock = () => { if (c._hold) { cancelAnimationFrame(c._hold.raf); clearInterval(c._hold.iv); clearTimeout(c._hold.to); c._timers.delete(c._hold.to); c._hold = null; } };
    c.hold = (text = '••••••', seconds = 45) => {
      stopClock();
      if (done) { const d = done; done = null; d(); }
      el.classList.remove('is-popping', 'is-puzzled');
      s.puzzled = false;
      secret.textContent = text;
      timer.style.strokeDashoffset = '0';
      el.classList.add('is-holding');
      s.expr = 'o'; renderFace();
      later(c, () => { if (!s.puzzled) { s.expr = 'happy'; renderFace(); } }, still() ? 0 : 700);
      if (!still()) { el.classList.remove('play-rise'); void el.getBoundingClientRect(); el.classList.add('play-rise'); later(c, () => el.classList.remove('play-rise'), 720); }
      const t0 = performance.now(), ms = Math.max(0, seconds * 1000);
      const h = { raf: 0, iv: 0, to: 0 };
      const step = () => { timer.style.strokeDashoffset = Math.min(1, (performance.now() - t0) / (ms || 1)).toFixed(4); };
      const loop = () => { step(); h.raf = requestAnimationFrame(loop); };
      if (still()) h.iv = setInterval(step, 1000); else h.raf = requestAnimationFrame(loop);
      h.to = later(c, () => c.pop(), ms);
      c._hold = h;
      return new Promise(res => { done = res; });
    };
    c.pop = () => {
      if (!el.classList.contains('is-holding')) return Promise.resolve();
      stopClock();
      timer.style.strokeDashoffset = '1';
      const fin = () => { const d = done; done = null; d && d(); };
      const settle = () => {
        el.classList.remove('is-holding', 'is-popping');
        s.puzzled = true; el.classList.add('is-puzzled'); renderFace();
        c._ox = -2; c._oy = -2.2; c._applyLook();
        later(c, () => { s.puzzled = false; el.classList.remove('is-puzzled'); s.expr = 'happy'; c._ox = c._oy = 0; renderFace(); }, 1200);
      };
      if (still()) { settle(); fin(); return Promise.resolve(); }
      el.classList.add('is-popping');
      return new Promise(res => later(c, () => { settle(); fin(); res(); }, 240));
    };
  }

  if (name === 'pidge') {
    c.sip = () => run('sip');
    c.sleep = (on = true) => c.pose(on ? 'sleep' : 'idle');
    c.wake = () => { c.sleep(false); return run('wake'); };
  }

  el.__char = c;
  live.add(c);
  io.observe(el);
  c._smil();
  return c;
}

/** The character definitions' public facts (poses, expressions, moves, props), for QA pages. */
export function describe(name) {
  const d = DEFS[name];
  return d && { poses: [...d.poses], expressions: [...d.exprs], moves: Object.keys(d.moves), props: Object.keys(d.props) };
}

export default { mount, renderSVG, describe, NAMES, LOGO_PKEY };
