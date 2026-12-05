// yours: "Yours for good" (spec §7.7).
// - Explode (scroll): envelope k flies out of the folder on the laptop screen into its grid slot with
//   u_k = clamp((hold − .4·rank/n) / .5), eased, on a small arc. A pure function of --hold.
// - Switch (role=radiogroup): home | leave (the envelopes glide into another app's window, 600 ms,
//   30 ms stagger) | copy (a dotted brass line to "a place you choose", sealed copies travel along it).
// - Exit "files become stars": at exit > 0 each envelope's centre is written as --hx{k}/--hy{k}
//   (.scene__cut coordinates) and as the position of a clone in .scene__exit. CSS does the rest from
//   --exit: clones shrink into brass dots, holes burn through the paper, the night shader shows.
import { clamp, lerp, ease } from '../ui.js';

const VBW = 560;
const N = 12;
const ORDER = ['home', 'leave', 'copy'];
const ROT = [-3, 2, -1.5, 3, 1, -2.5, 2.5, -1, -3, 1.5, -2, 2];
const grid = (xs, ys) => ys.flatMap((y) => xs.map((x) => [x, y]));
const LAYOUTS = {
  // home: grid slots (hs = envelope scale); copy: the same grid nudged left for the house; win: slots
  // inside the other app's window (ws); rank: launch order out of the folder (top row first, centre out)
  desk: { n: 12, home: grid([142, 234, 326, 418], [58, 138, 218]), copy: grid([104, 196, 288, 380], [58, 138, 218]), hs: 1,
    win: grid([352, 428, 504], [106, 162, 218, 274]), ws: 0.78, rank: [2, 0, 1, 3, 6, 4, 5, 7, 10, 8, 9, 11] },
  mob: { n: 6, home: grid([122, 258, 394], [84, 212]), copy: grid([110, 240, 370], [84, 212]), hs: 1.35,
    win: grid([376, 480], [114, 186, 258]), ws: 1, rank: [1, 0, 2, 4, 3, 5] },
};
// per-hole radius factors: the burn grows unevenly, like real paper
const F = [1.12, 0.9, 1.02, 0.86, 0.96, 1.2, 0.88, 1.06, 0.93, 1.1, 0.84, 1.0];
const PEEK = [[257, 381, -10, 0.42], [270, 377, 3, 0.42], [283, 382, 11, 0.42]];  // the first three peek out of the folder
const MOUTH = [270, 399];                                                           // the rest wait inside it
const LINE = [374, 356, 466, 356, 506, 300, 506, 154];                             // laptop → house (cubic)
const TWEEN = 600, STAGGER = 30, FLY_MS = 2600;
const DESC = [0, 0.03, 0.06, 0.02, 0.05, 0.08, 0.01, 0.07, 0.04, 0.09, 0.03, 0.06];   // per-star delay of the shrink

const smMQ = matchMedia('(max-width: 767.98px)');

export function init(sectionEl, ctx) {
  const { t, motion, scenes, ui } = ctx;
  const $ = (s) => sectionEl.querySelector(s);
  const $$ = (s) => [...sectionEl.querySelectorAll(s)];
  const cut = $('.scene__cut');
  const exitEl = $('.scene__exit');
  const sky = $('.yours__sky');
  const fig = $('.yours__fig');
  const envs = $$('.yours__env');
  const ghosts = $$('.yours__ghost');
  const flyers = $$('.yours__flyer');
  const folders = $$('.yours__folder');
  const sw = $('.yours__switch');
  const radios = $$('.yours__opt');
  const caps = $$('.yours__cap');
  const live = $('[data-yours-live]');
  const title = $('#yours-title');
  const noteT = $('.yours__note-t');
  const pipBox = $('.yours__pip');
  if (!cut || !fig || envs.length !== N || !sw) return;

  const holes = (typeof CSS !== 'undefined') && (CSS.supports('mask-composite', 'intersect') || CSS.supports('-webkit-mask-composite', 'source-in'));
  if (!holes) sectionEl.classList.add('no-holes');
  let lay = smMQ.matches ? LAYOUTS.mob : LAYOUTS.desk;
  // one radial layer per visible envelope; the cut keeps paper only outside every hole (mask-composite intersect)
  const ember = $('.yours__ember');
  let FK = F;
  const R = (f) => `calc(var(--hr) * ${f}`;
  function masks() {
    FK = F.slice(0, lay.n).map((f, k) => Math.max(f, F[k + lay.n] || 0));
    cut.style.setProperty('--holes', FK.map((f, k) => `radial-gradient(circle at var(--hx${k}) var(--hy${k}),transparent ${R(f)}),#000 ${R(f)} + 1px))`).join(','));
    ember?.style.setProperty('--embers', FK.map((f, k) => `radial-gradient(circle at var(--hx${k}) var(--hy${k}),transparent ${R(f)}),var(--e1) ${R(f)}),`
      + `var(--e2) ${R(f)} + 2px),var(--e3) ${R(f)} + 5px),var(--e4) ${R(f)} + 16px),transparent ${R(f)} + 42px))`).join(','));
  }
  masks();

  let state = 'home';
  let hold = 0, exit = 0, burning = false, visible = false;
  let geo = null, geoDirty = true;
  let raf = 0, pip = null, pipPose = '';
  const setAttr = (el, name, val) => { if (el['_' + name] !== val) { el['_' + name] = val; el.setAttribute(name, val); } };
  const setVar = (el, name, val) => { const k = '_v' + name; if (el[k] !== val) { el[k] = val; el.style.setProperty(name, val); } };

  // ---- stars: one clone per envelope in .scene__exit ----------------------------------------
  const stars = envs.map((env, k) => {
    const s = document.createElement('div');
    s.className = 'yours__star';
    const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
    svg.setAttribute('class', 'yours__sv');
    svg.setAttribute('viewBox', '-50 -45 100 90');
    svg.setAttribute('focusable', 'false');
    svg.innerHTML = env.innerHTML;
    const dot = document.createElement('i');
    dot.className = 'yours__dot';
    s.append(svg, dot);
    s.style.setProperty('--d', String(DESC[k]));
    sky.append(s);
    return s;
  });

  // ---- targets and the state tween ------------------------------------------------------------
  const slot = (k, st = state) => {
    const i = k % lay.n;
    if (st === 'leave') return { x: lay.win[i][0], y: lay.win[i][1], s: lay.ws, r: 0 };
    const g = st === 'copy' ? lay.copy : lay.home;
    return { x: g[i][0], y: g[i][1], s: lay.hs, r: ROT[k] };
  };
  const tw = envs.map((_, k) => ({ from: slot(k), to: slot(k), t0: -1e9 }));
  const tweenAt = (k, now) => {
    const w = tw[k];
    const p = clamp((now - w.t0) / TWEEN);
    const a = ease.inOut(p);
    const d = Math.hypot(w.to.x - w.from.x, w.to.y - w.from.y);
    return {
      x: lerp(w.from.x, w.to.x, a),
      y: lerp(w.from.y, w.to.y, a) - (d > 8 ? Math.sin(Math.PI * a) * Math.min(34, d * 0.18) : 0),
      s: lerp(w.from.s, w.to.s, a), r: lerp(w.from.r, w.to.r, a), live: p < 1,
    };
  };
  const retarget = (instant) => {
    const now = performance.now();
    envs.forEach((_, k) => {
      const cur = tweenAt(k, now);
      tw[k] = { from: { x: cur.x, y: cur.y, s: cur.s, r: cur.r }, to: slot(k), t0: instant ? -1e9 : now + STAGGER * (k % lay.n) };
    });
    kick();
  };

  // ---- one render: explode (hold) × state tween (time) → transforms; stars when burning ------
  const pos = envs.map(() => ({ x: 0, y: 0, s: 1, r: 0 }));
  function render(now = performance.now()) {
    let tweening = false;
    for (let k = 0; k < N; k++) {
      const env = envs[k];
      const T = tweenAt(k, now);
      if (T.live) tweening = true;
      const rank = lay.rank[k % lay.n] + (k >= lay.n ? lay.n : 0);
      const u = clamp((hold - (0.4 * rank) / lay.n) / 0.5);
      const st = rank < 3 ? PEEK[rank] : [MOUTH[0] + ((rank % 3) - 1) * 9, MOUTH[1], 0, 0.3];
      const ex = ease.outQuad(u), ey = 1 - Math.pow(1 - u, 3.2), es = ease.outCubic(u);
      const P = pos[k];
      P.x = lerp(st[0], T.x, ex);
      P.y = lerp(st[1], T.y, ey);
      P.s = lerp(st[3], 1, es) * T.s;
      P.r = lerp(st[2], T.r, es);
      setAttr(env, 'transform', `translate(${P.x.toFixed(1)} ${P.y.toFixed(1)}) rotate(${P.r.toFixed(2)}) scale(${P.s.toFixed(3)})`);
      setVar(env, '--ls', T.s.toFixed(3));
      setVar(env, 'opacity', rank < 3 || u > 0.001 ? '1' : '0');
      const gh = ghosts[k];
      if (gh) {
        setAttr(gh, 'transform', `translate(${T.x.toFixed(1)} ${T.y.toFixed(1)}) scale(${T.s.toFixed(3)})`);
        setVar(gh, 'opacity', (1 - clamp((u - 0.75) / 0.25)).toFixed(3));
      }
    }
    const lift = (-8 * ease.outCubic(clamp(hold / 0.3))).toFixed(2);
    for (const f of folders) setAttr(f, 'transform', `translate(0 ${lift})`);
    updatePip();
    if (burning) writeStars();
    flyFrame(now);
    return tweening;
  }

  // ---- exit geometry: envelope centres in .scene__cut and .scene__exit coordinates -----------
  function measure() {
    const fr = fig.getBoundingClientRect(), cr = cut.getBoundingClientRect(), er = exitEl.getBoundingClientRect();
    if (!fr.width) return;
    geo = { k: fr.width / VBW, fx: fr.left - cr.left, fy: fr.top - cr.top, ex: er.left - cr.left, ey: er.top - cr.top, ew: er.width, eh: er.height || scenes.V };
    geoDirty = false;
    setVar(sectionEl, '--k', geo.k.toFixed(4));
  }
  function writeStars() {
    if (geoDirty || !geo) measure();
    if (!geo) return;
    const g = geo, pts = [];
    for (let k = 0; k < lay.n; k++) {
      const P = pos[k];
      const cx = g.fx + P.x * g.k, cy = g.fy + P.y * g.k;
      setVar(cut, `--hx${k}`, cx.toFixed(1) + 'px');
      setVar(cut, `--hy${k}`, cy.toFixed(1) + 'px');
      const ox = cx - g.ex, oy = cy - g.ey;
      pts.push([ox, oy, FK[k]]);
      const s = stars[k];
      setVar(s, '--x', ox.toFixed(1) + 'px');
      setVar(s, '--y', oy.toFixed(1) + 'px');
      setVar(s, '--r', P.r.toFixed(2) + 'deg');
      setVar(s, '--w', (100 * g.k * P.s).toFixed(1) + 'px');
      setVar(s, '--ls', P.s.toFixed(3));
    }
    // the holes must cover the whole viewport at exit = 1: at least 0.7 × diagonal (spec), more if needed
    let need = 0;
    for (const [qx, qy] of [[0, 0], [g.ew, 0], [0, g.eh], [g.ew, g.eh]]) {
      let m = Infinity;
      for (const [px, py, f] of pts) m = Math.min(m, Math.hypot(qx - px, qy - py) / f);
      need = Math.max(need, m);
    }
    setVar(cut, '--rmax', Math.ceil(Math.max(0.7 * Math.hypot(g.ew, g.eh), need * 1.06 + 8)) + 'px');
  }

  // ---- copies travelling to "a place you choose" ---------------------------------------------
  const bez = (p) => {
    const q = 1 - p, a = q * q * q, b = 3 * q * q * p, c = 3 * q * p * p, d = p * p * p;
    return [a * LINE[0] + b * LINE[2] + c * LINE[4] + d * LINE[6], a * LINE[1] + b * LINE[3] + c * LINE[5] + d * LINE[7]];
  };
  // hidden while the paper burns: no per-frame repaints under the mask
  const flying = () => state === 'copy' && visible && !burning && !motion.still;
  function flyFrame(now) {
    if (state !== 'copy' || burning) return;
    flyers.forEach((f, i) => {
      const p = motion.still ? 0.24 + i * 0.26 : ((now / FLY_MS) + i / 3) % 1;
      const [x, y] = bez(p);
      const o = motion.still ? 1 : clamp(p / 0.1) * (1 - clamp((p - 0.86) / 0.14));
      setAttr(f, 'transform', `translate(${x.toFixed(1)} ${y.toFixed(1)}) rotate(${(-12 * Math.sin(Math.PI * p)).toFixed(1)}) scale(.48)`);
      setVar(f, 'opacity', o.toFixed(3));
    });
  }

  function loop(now) {
    raf = 0;
    const tweening = render(now);
    if (tweening || flying()) raf = requestAnimationFrame(loop);
  }
  function kick() { if (!raf) raf = requestAnimationFrame(loop); }

  // ---- Pip ------------------------------------------------------------------------------------
  function updatePip() {
    if (!pip || !pip.el) return;
    const p = state === 'leave' ? 'wave' : hold > 0.06 ? 'point' : 'idle';
    if (p !== pipPose) { pipPose = p; pip.pose(p); }
  }
  function pipLook() {
    if (!pip || !pip.el) return;
    const r = fig.getBoundingClientRect();
    const tx = state === 'leave' ? 428 : state === 'copy' ? 506 : 280;
    const ty = state === 'leave' ? 180 : state === 'copy' ? 110 : 140;
    pip.lookAt(r.left + (tx / VBW) * r.width, r.top + (ty / VBW) * r.width);
  }
  async function mountPip() {
    const chars = ctx.chars;
    if (!pipBox || !chars || chars.stub) return;
    try {
      pip = await chars.mount(pipBox, 'pip', { size: smMQ.matches ? 72 : 96, pose: 'idle', hidden: true, track: false, label: null });
    } catch (e) { pip = null; return; }
    if (!pip || !pip.el) { pip = null; return; }
    pipPose = 'idle';
    updatePip();
    ui.onVisible(fig, (on) => {
      if (!on) return;
      pip.play('appear').then(pipLook);
    }, { once: true, threshold: 0.35 });
  }

  // ---- the switch -----------------------------------------------------------------------------
  function setState(next, { announce = false, focus = false } = {}) {
    if (!ORDER.includes(next)) return;
    const idx = ORDER.indexOf(next);
    radios.forEach((b, i) => {
      b.setAttribute('aria-checked', String(i === idx));
      b.tabIndex = i === idx ? 0 : -1;
    });
    if (focus) radios[idx].focus();
    if (next === state) return;
    state = next;
    sw.dataset.on = state;
    sectionEl.classList.toggle('is-leave', state === 'leave');
    sectionEl.classList.toggle('is-copy', state === 'copy');
    caps.forEach((c) => c.classList.toggle('is-on', c.dataset.state === state));
    if (announce && live) live.textContent = t(`yours.c_${state}`);
    retarget(motion.reduced);
    updatePip();
    pipLook();
  }
  sw.addEventListener('click', (e) => {
    const b = e.target.closest('.yours__opt');
    if (b) setState(b.dataset.state, { announce: true });
  });
  sw.addEventListener('keydown', (e) => {
    const i = ORDER.indexOf(state);
    let j = null;
    if (e.key === 'ArrowRight' || e.key === 'ArrowDown') j = (i + 1) % 3;
    else if (e.key === 'ArrowLeft' || e.key === 'ArrowUp') j = (i + 2) % 3;
    else if (e.key === 'Home') j = 0;
    else if (e.key === 'End') j = 2;
    if (j == null) return;
    e.preventDefault();
    setState(ORDER[j], { announce: true, focus: true });
  });

  // ---- strings built in JS (re-rendered on langchange) -----------------------------------------
  function strings() {
    const words = t('yours.envelopes').split(/\s*·\s*/);
    envs.forEach((env, k) => {
      const w = words[k] || '';
      const a = env.querySelector('.ye-lbl'), b = stars[k].querySelector('.ye-lbl');
      if (a) a.textContent = w;
      if (b) b.textContent = w;
    });
    const s = t('yours.title'), i = s.indexOf('. ');
    if (title && i > 0) {
      const a = document.createElement('span'), b = document.createElement('span');
      a.textContent = s.slice(0, i + 1);
      b.className = 'yours__lock';
      b.textContent = s.slice(i + 2);
      title.replaceChildren(a, ' ', b);
    }
    const n = t('yours.pass_note'), q = n.indexOf('? ');
    if (noteT && q > 0) {
      const strong = document.createElement('strong');
      strong.textContent = n.slice(0, q + 1);
      noteT.replaceChildren(strong, ' ' + n.slice(q + 2));
    }
  }
  document.addEventListener('langchange', () => {
    strings();
    if (live) live.textContent = '';
  });

  // ---- layout ---------------------------------------------------------------------------------
  function relayout() {
    const next = smMQ.matches ? LAYOUTS.mob : LAYOUTS.desk;
    if (next !== lay) {
      lay = next;
      masks();
      retarget(true);
    }
    geoDirty = true;
    measure();
    render();
  }
  smMQ.addEventListener?.('change', relayout);
  scenes.on('layout', () => { geoDirty = true; });
  if ('ResizeObserver' in window) {
    const ro = new ResizeObserver(() => { geoDirty = true; measure(); render(); });
    ro.observe(fig);
    ro.observe(cut);
  }

  motion.on('change', ({ reduced }) => {
    if (reduced && burning) { burning = false; sectionEl.classList.remove('is-burn'); }
    render();
    kick();
  });
  ui.onVisible(sectionEl, (on) => { visible = on; if (on) kick(); }, { rootMargin: '10% 0px' });

  // ---- scroll ---------------------------------------------------------------------------------
  scenes.observe(sectionEl, (st) => {
    hold = st.hold;
    exit = st.exit;
    const burn = exit > 0 && !motion.reduced;
    if (burn !== burning) {
      burning = burn;
      if (burn) geoDirty = true; else kick();
      sectionEl.classList.toggle('is-burn', burn);
    }
    render();
  });

  // ---- go ---------------------------------------------------------------------------------------
  strings();
  measure();
  render();
  live?.removeAttribute('data-i18n');
  return mountPip();
}
